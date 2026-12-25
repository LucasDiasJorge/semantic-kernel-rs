//! O motor: quem conversa com o modelo.
//!
//! O crate traz dois: [`ClaudeCode`](crate::ClaudeCode) e
//! [`Copilot`](crate::Copilot). Para outro (uma API HTTP, um modelo local, um de
//! mentira nos testes), implemente [`Motor`] ou passe uma closure.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::argumentos::Argumentos;
use crate::controle::{Controle, Progresso};
use crate::erro::{Erro, Resultado};
use crate::kernel::Kernel;

/// Quem recebe um pedido e devolve a resposta do modelo.
///
/// Uma closure com esta forma já é um motor. É assim que se testa sem gastar token:
///
/// ```
/// use semantic_kernel_rs::prelude::*;
///
/// let kernel = Kernel::construtor()
///     .motor(|pedido: &Pedido, _: &Contexto| Ok(Resposta::de_texto(pedido.mensagem.to_uppercase())))
///     .construir()?;
/// assert_eq!(kernel.perguntar("oi, {{nome}}", args! { "nome" => "Ana" })?, "OI, ANA");
/// # Ok::<(), Erro>(())
/// ```
pub trait Motor: Send + Sync {
    fn executar(&self, pedido: &Pedido, ctx: &Contexto) -> Resultado<Resposta>;
}

impl<F> Motor for F
where
    F: Fn(&Pedido, &Contexto) -> Resultado<Resposta> + Send + Sync,
{
    fn executar(&self, pedido: &Pedido, ctx: &Contexto) -> Resultado<Resposta> {
        self(pedido, ctx)
    }
}

/// O pedido de uma execução, já montado pelo kernel. Um motor usa o que souber
/// cumprir, mas não libera ao modelo mais do que está em `ferramentas`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Pedido {
    /// O nome do agente.
    pub agente: String,
    /// Onde o agente trabalha.
    pub pasta: PathBuf,
    /// `None` = o padrão do motor.
    pub modelo: Option<String>,
    pub esforco: Option<String>,
    /// As instruções do agente.
    pub sistema: String,
    pub mensagem: String,
    /// Ferramentas do motor liberadas. Vazio = nenhuma.
    pub ferramentas: Vec<String>,
    /// O JSON Schema da resposta. `None` = texto livre.
    pub schema: Option<Value>,
    /// Servidores MCP de fora.
    pub mcp: Map<String, Value>,
}

impl Pedido {
    /// O agente pode criar e alterar arquivos?
    pub fn edita(&self) -> bool {
        self.tem_ferramenta(&["Edit", "Write", "NotebookEdit"])
    }

    /// O agente pode rodar comandos?
    pub fn roda_comandos(&self) -> bool {
        self.tem_ferramenta(&["Bash", "PowerShell"])
    }

    fn tem_ferramenta(&self, nomes: &[&str]) -> bool {
        // "Bash(npm test:*)" também é Bash.
        self.ferramentas
            .iter()
            .any(|f| nomes.contains(&f.split('(').next().unwrap_or(f)))
    }

    /// Sistema, mensagem e formato da resposta num texto só, para um motor que não
    /// tem prompt de sistema nem JSON Schema. O kernel acha o JSON na resposta.
    pub fn num_texto_so(&self) -> String {
        let mut partes = vec![self.sistema.trim().to_string(), self.mensagem.trim().to_string()];
        if let Some(schema) = &self.schema {
            partes.push(format!(
                "## Como entregar a resposta\n\nSua ÚLTIMA mensagem deve ser só o JSON da resposta, dentro de um bloco ```json … ```. Nada depois dele. Não grave a resposta em arquivo.\n\nO JSON segue exatamente este JSON Schema:\n\n```json\n{schema:#}\n```"
            ));
        }
        partes.retain(|p| !p.is_empty());
        partes.join("\n\n---\n\n")
    }
}

/// O que o modelo respondeu.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Resposta {
    pub texto: String,
    /// O JSON, quando o agente tem um formato de resposta.
    pub estruturado: Option<Value>,
    pub uso: Uso,
    /// Quanto levou, com as funções que o modelo chamou.
    pub duracao: Duration,
}

/// O gasto de uma execução. Zero quando o motor não informa (é o caso do Copilot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Uso {
    pub custo_usd: f64,
    /// Conta também o que veio do cache.
    pub tokens_entrada: u64,
    pub tokens_saida: u64,
}

impl Resposta {
    pub fn de_texto(texto: impl Into<String>) -> Self {
        Self {
            texto: texto.into(),
            ..Default::default()
        }
    }

    pub fn de_json(valor: Value) -> Self {
        Self {
            texto: valor.to_string(),
            estruturado: Some(valor),
            ..Default::default()
        }
    }

    pub fn com_uso(mut self, uso: Uso) -> Self {
        self.uso = uso;
        self
    }

    /// Lê a resposta como `T`: o tipo passado a [`Agente::responde`](crate::Agente::responde),
    /// ou `String` se o agente responde em texto livre.
    pub fn ler<T: DeserializeOwned>(&self) -> Resultado<T> {
        serde_json::from_value(self.valor()).map_err(|e| Erro::Formato(e.to_string()))
    }

    /// O JSON, ou o texto como JSON string.
    pub(crate) fn valor(&self) -> Value {
        self.estruturado
            .clone()
            .unwrap_or_else(|| Value::String(self.texto.clone()))
    }
}

/// Uma função oferecida ao modelo.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DefinicaoDeFuncao {
    /// `plugin-funcao`: os modelos não aceitam ponto no nome de uma ferramenta.
    pub nome: String,
    pub descricao: String,
    /// JSON Schema.
    pub parametros: Value,
}

/// O que o motor usa durante a execução: mostrar progresso, saber se deve parar e
/// chamar as funções que o agente pode usar.
#[derive(Clone)]
pub struct Contexto {
    pub(crate) kernel: Kernel,
    /// `plugin.funcao` de cada função liberada.
    pub(crate) funcoes: Vec<String>,
    progresso: Option<Progresso>,
    /// Qualquer uma ligada para esta execução.
    paradas: Vec<Arc<AtomicBool>>,
    fim: Option<(Instant, Duration)>,
    /// Quantas funções semânticas há acima desta, uma chamando a outra.
    profundidade: usize,
}

/// Uma função semântica pode chamar outra, mas não sem fim: cada uma custa dinheiro.
const PROFUNDIDADE_MAXIMA: usize = 5;

impl Contexto {
    pub(crate) fn novo(kernel: Kernel, controle: &Controle) -> Self {
        Self {
            kernel,
            funcoes: Vec::new(),
            progresso: controle.progresso.clone(),
            paradas: vec![controle.parada.clone()],
            fim: controle.prazo.map(|p| (Instant::now() + p, p)),
            profundidade: 0,
        }
    }

    pub(crate) fn com_funcoes(&self, funcoes: Vec<String>) -> Self {
        Self {
            funcoes,
            ..self.clone()
        }
    }

    /// O contexto de uma função semântica chamada dentro desta execução.
    pub(crate) fn mais_fundo(&self, funcao: &str) -> Resultado<Self> {
        if self.profundidade >= PROFUNDIDADE_MAXIMA {
            return Err(format!("{funcao}: {PROFUNDIDADE_MAXIMA} funções semânticas, uma dentro da outra. Parei antes de virar um laço sem fim.").into());
        }
        Ok(Self {
            profundidade: self.profundidade + 1,
            ..self.clone()
        })
    }

    /// Um contexto que também para quando `parada` ligar.
    pub(crate) fn com_parada(&self, parada: Arc<AtomicBool>) -> Self {
        let mut ctx = self.clone();
        ctx.paradas.push(parada);
        ctx
    }

    /// Mostra uma frase curta a quem acompanha.
    pub fn progresso(&self, linha: &str) {
        if let Some(f) = &self.progresso {
            f(linha);
        }
    }

    /// Erro se pediram para parar ou se o prazo acabou. Chame de vez em quando num
    /// trabalho demorado: `ctx.conferir()?`.
    pub fn conferir(&self) -> Resultado<()> {
        if self.paradas.iter().any(|p| p.load(Ordering::SeqCst)) {
            return Err(Erro::Parado);
        }
        match self.fim {
            Some((fim, prazo)) if Instant::now() >= fim => Err(Erro::Prazo(prazo)),
            _ => Ok(()),
        }
    }

    /// As funções que o modelo pode chamar nesta execução.
    pub fn funcoes(&self) -> Vec<DefinicaoDeFuncao> {
        self.funcoes
            .iter()
            .filter_map(|completo| {
                let f = self.kernel.funcao(completo).ok()?;
                Some(DefinicaoDeFuncao {
                    nome: completo.replace('.', "-"),
                    descricao: f.descricao.clone(),
                    parametros: f.parametros.clone(),
                })
            })
            .collect()
    }

    /// Chama uma função a pedido do modelo, pelo nome de [`funcoes`](Self::funcoes).
    /// Só as liberadas para o agente; passa pelos filtros.
    pub fn chamar(&self, nome: &str, args: Argumentos) -> Resultado<Value> {
        self.conferir()?;
        let completo = nome.replace('-', ".");
        if !self.funcoes.contains(&completo) {
            return Err(format!("Não existe a função {nome}, ou este agente não pode usá-la.").into());
        }
        self.progresso(&format!("Função {completo}"));
        self.kernel.invocar_no(&completo, args, self)
    }
}

/// Acha o JSON da resposta num texto: o do último bloco ```json, ou o último objeto
/// solto. Sempre o objeto **inteiro**, nunca um que está dentro de outro.
pub(crate) fn extrair_json(texto: &str) -> Option<Value> {
    ultimo_objeto(texto, "```json").or_else(|| ultimo_objeto(texto, "{"))
}

/// Tenta ler um objeto a partir de cada `marca`, da esquerda para a direita. O que
/// está dentro de um objeto já lido é pulado: pode haver `{` e até ```json nos textos dele.
fn ultimo_objeto(texto: &str, marca: &str) -> Option<Value> {
    let mut ultimo = None;
    let mut de = 0;
    while let Some(i) = texto[de..].find(marca) {
        let marca_em = de + i;
        let inicio = if marca == "{" { marca_em } else { marca_em + marca.len() };
        let mut leitor = serde_json::Deserializer::from_str(&texto[inicio..]).into_iter::<Value>();
        de = match leitor.next() {
            Some(Ok(v @ Value::Object(_))) => {
                ultimo = Some(v);
                inicio + leitor.byte_offset()
            }
            _ => marca_em + marca.len(),
        };
    }
    ultimo
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_do_ultimo_bloco_ou_do_ultimo_objeto() {
        let t = "Pensando…\n```json\n{\"a\":1}\n```\nmais\n```json\n{\"a\":2}\n```\nfim {\"a\":3}";
        assert_eq!(extrair_json(t).unwrap()["a"], 2);
        assert_eq!(extrair_json("fim: {\"ok\": true} pronto").unwrap()["ok"], true);
        assert!(extrair_json("nada aqui, nem {isto}").is_none());
    }

    #[test]
    fn json_vem_inteiro_mesmo_com_objetos_dentro() {
        let v = json!({"nota": 6, "achados": [{"arquivo": "a.rs"}, {"arquivo": "b.rs"}]});
        assert_eq!(extrair_json(&v.to_string()).unwrap(), v);
        assert_eq!(extrair_json(&format!("Pronto:\n{v:#}\n")).unwrap(), v);
    }

    #[test]
    fn bloco_de_codigo_dentro_de_um_texto_do_json_nao_atrapalha() {
        let v = json!({"spec": "Exemplo:\n```json\n{ \"x\": 1 }\n```\nfim", "ok": true});
        assert_eq!(extrair_json(&format!("```json\n{v}\n```")).unwrap(), v);
        assert_eq!(extrair_json(&v.to_string()).unwrap(), v);
    }
}
