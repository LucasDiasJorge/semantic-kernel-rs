//! O kernel: junta motores, plugins e filtros, e executa.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::agente::Agente;
use crate::argumentos::{em_texto, Argumentos};
use crate::controle::Controle;
use crate::erro::{regra, Erro, Resultado};
use crate::filtro::Filtro;
use crate::funcao::{Corpo, Funcao, Plugin};
use crate::modelo::{nome_valido, partes, Parte};
use crate::motor::{extrair_json, Contexto, Motor, Pedido, Resposta};

/// O nome do motor registrado com [`ConstrutorDoKernel::motor`].
const MOTOR_PRINCIPAL: &str = "principal";

/// Os modelos aceitam nomes de ferramenta de até 64 caracteres, e o prefixo do
/// servidor MCP (`mcp__kernel__`) conta.
const MAXIMO_DO_NOME: usize = 50;

struct Interno {
    motores: BTreeMap<String, Arc<dyn Motor>>,
    plugins: Vec<Plugin>,
    filtros: Vec<Arc<dyn Filtro>>,
}

/// O ponto de entrada. É barato de clonar e pode ir para outras threads.
///
/// ```no_run
/// use semantic_kernel_rs::prelude::*;
///
/// let kernel = Kernel::construtor().motor(ClaudeCode::novo()).construir()?;
/// println!("{}", kernel.perguntar("Explique {{assunto}} em uma frase.", args! { "assunto" => "RAII" })?);
/// # Ok::<(), Erro>(())
/// ```
#[derive(Clone)]
pub struct Kernel {
    interno: Arc<Interno>,
    pasta: PathBuf,
}

impl Kernel {
    pub fn construtor() -> ConstrutorDoKernel {
        ConstrutorDoKernel::default()
    }

    /// O mesmo kernel, trabalhando em outra pasta. Este continua como está.
    pub fn na_pasta(&self, pasta: impl Into<PathBuf>) -> Self {
        Self {
            interno: self.interno.clone(),
            pasta: pasta.into(),
        }
    }

    // -----------------------------------------------------------------------
    // Executar
    // -----------------------------------------------------------------------

    /// Preenche o template e pergunta ao motor principal, sem agente nem ferramentas.
    pub fn perguntar(&self, template: &str, args: Argumentos) -> Resultado<String> {
        let mensagem = self.renderizar(template, &args)?;
        Ok(self.executar(&Agente::novo("assistente"), mensagem)?.texto)
    }

    /// Pede algo a um agente e espera a resposta. A mensagem vai como está: não é um
    /// template (para isso, [`renderizar`](Self::renderizar) ou uma função semântica).
    pub fn executar(&self, agente: &Agente, mensagem: impl Into<String>) -> Resultado<Resposta> {
        self.executar_com(agente, mensagem, &Controle::novo())
    }

    /// Como [`executar`](Self::executar), com progresso, parada e prazo.
    pub fn executar_com(
        &self,
        agente: &Agente,
        mensagem: impl Into<String>,
        controle: &Controle,
    ) -> Resultado<Resposta> {
        self.executar_no(agente, mensagem.into(), &Contexto::novo(self.clone(), controle))
    }

    fn executar_no(&self, agente: &Agente, mensagem: String, ctx: &Contexto) -> Resultado<Resposta> {
        let motor = self.motor_de(agente)?;
        let ctx = ctx.com_funcoes(self.resolver(&agente.funcoes)?);
        let mut pedido = self.pedido(agente, mensagem);
        for f in &self.interno.filtros {
            f.antes_do_pedido(&mut pedido)?;
        }
        ctx.conferir()?;

        let inicio = Instant::now();
        let mut resposta = motor.executar(&pedido, &ctx)?;
        resposta.duracao = inicio.elapsed();
        if pedido.schema.is_some() && resposta.estruturado.is_none() {
            resposta.estruturado = extrair_json(&resposta.texto);
            if resposta.estruturado.is_none() {
                let comeco: String = resposta.texto.trim().chars().take(200).collect();
                return Err(Erro::Formato(format!(
                    "{} respondeu sem o JSON pedido: \"{comeco}\"",
                    agente.nome
                )));
            }
        }
        for f in &self.interno.filtros {
            f.depois_da_resposta(&pedido, &mut resposta)?;
        }
        Ok(resposta)
    }

    /// O pedido que o motor receberia, sem executar. Para ver o prompt antes de
    /// gastar token, e para testar.
    pub fn pedido(&self, agente: &Agente, mensagem: impl Into<String>) -> Pedido {
        Pedido {
            agente: agente.nome.clone(),
            pasta: self.pasta.clone(),
            modelo: agente.modelo.clone(),
            esforco: agente.esforco.clone(),
            sistema: agente.instrucoes.trim().to_string(),
            mensagem: mensagem.into(),
            ferramentas: agente.ferramentas.clone(),
            schema: agente.schema.clone(),
            mcp: agente.mcp.clone(),
        }
    }

    /// Preenche um template: `{{variavel}}` com os argumentos e `{{plugin.funcao}}`
    /// com o resultado da função.
    pub fn renderizar(&self, template: &str, args: &Argumentos) -> Resultado<String> {
        self.renderizar_no(template, args, &Contexto::novo(self.clone(), &Controle::novo()))
    }

    fn renderizar_no(&self, template: &str, args: &Argumentos, ctx: &Contexto) -> Resultado<String> {
        let mut saida = String::new();
        for parte in partes(template)? {
            match parte {
                Parte::Texto(t) => saida.push_str(t),
                Parte::Variavel(v) => {
                    saida.push_str(&args.texto(v).ok_or_else(|| regra!("Faltou o argumento \"{v}\"."))?)
                }
                Parte::Funcao(f) => saida.push_str(&em_texto(&self.invocar_no(f, args.clone(), ctx)?)),
            }
        }
        Ok(saida)
    }

    // -----------------------------------------------------------------------
    // Funções
    // -----------------------------------------------------------------------

    /// Chama `plugin.funcao`, nativa ou semântica, e lê o resultado como `T`.
    ///
    /// ```
    /// # use semantic_kernel_rs::prelude::*;
    /// # use serde_json::json;
    /// let kernel = Kernel::construtor()
    ///     .plugin(Plugin::novo("sistema").funcao(Funcao::nativa("versao", "A versão", |_: Vazio| Ok("1.0"))))
    ///     .construir()?;
    /// let versao: String = kernel.invocar("sistema.versao", args! {})?;
    /// # assert_eq!(versao, "1.0");
    /// # Ok::<(), Erro>(())
    /// ```
    pub fn invocar<T: DeserializeOwned>(&self, funcao: &str, args: Argumentos) -> Resultado<T> {
        self.invocar_com(funcao, args, &Controle::novo())
    }

    /// Como [`invocar`](Self::invocar), com progresso, parada e prazo.
    pub fn invocar_com<T: DeserializeOwned>(
        &self,
        funcao: &str,
        args: Argumentos,
        controle: &Controle,
    ) -> Resultado<T> {
        let valor = self.invocar_no(funcao, args, &Contexto::novo(self.clone(), controle))?;
        serde_json::from_value(valor).map_err(|e| Erro::Formato(format!("{funcao}: {e}")))
    }

    pub(crate) fn invocar_no(&self, completo: &str, mut args: Argumentos, ctx: &Contexto) -> Resultado<Value> {
        let funcao = self.funcao(completo)?;
        for f in &self.interno.filtros {
            f.antes_da_funcao(completo, &mut args)?;
        }
        let mut valor = match &funcao.corpo {
            Corpo::Nativa(f) => f(args)?,
            Corpo::Semantica { agente, template } => {
                let ctx = ctx.mais_fundo(completo)?;
                let mensagem = self.renderizar_no(template, &args, &ctx)?;
                self.executar_no(agente, mensagem, &ctx)?.valor()
            }
        };
        for f in &self.interno.filtros {
            f.depois_da_funcao(completo, &mut valor)?;
        }
        Ok(valor)
    }

    /// Todas as funções registradas, como `plugin.funcao`.
    pub fn funcoes(&self) -> impl Iterator<Item = (String, &Funcao)> {
        self.interno
            .plugins
            .iter()
            .flat_map(|p| p.funcoes.iter().map(move |f| (format!("{}.{}", p.nome, f.nome), f)))
    }

    pub(crate) fn funcao(&self, completo: &str) -> Resultado<&Funcao> {
        let achada = completo.split_once('.').and_then(|(plugin, nome)| {
            let plugin = self.interno.plugins.iter().find(|p| p.nome == plugin)?;
            plugin.funcoes.iter().find(|f| f.nome == nome)
        });
        achada.ok_or_else(|| regra!("Não existe a função \"{completo}\" (o nome é plugin.funcao)."))
    }

    /// De `["clima", "banco.buscar", "*"]` para a lista de `plugin.funcao`, sem repetir.
    fn resolver(&self, pedidas: &[String]) -> Resultado<Vec<String>> {
        let mut saida: Vec<String> = Vec::new();
        for pedida in pedidas {
            let casam: Vec<String> = self
                .funcoes()
                .map(|(completo, _)| completo)
                .filter(|c| pedida == "*" || c == pedida || c.split('.').next() == Some(pedida))
                .collect();
            if casam.is_empty() && pedida != "*" {
                return Err(regra!("Nenhuma função ou plugin \"{pedida}\" no kernel."));
            }
            for c in casam {
                if !saida.contains(&c) {
                    saida.push(c);
                }
            }
        }
        Ok(saida)
    }

    fn motor_de(&self, agente: &Agente) -> Resultado<&Arc<dyn Motor>> {
        let nome = agente.motor.as_deref().unwrap_or(MOTOR_PRINCIPAL);
        self.interno.motores.get(nome).ok_or_else(|| match &agente.motor {
            Some(nome) => regra!(
                "O agente {} pede o motor \"{nome}\", que não foi registrado.",
                agente.nome
            ),
            None => regra!("Este kernel não tem motor. Registre um: Kernel::construtor().motor(ClaudeCode::novo())."),
        })
    }

    /// Confere o que dá para conferir sem executar nada.
    fn conferir(&self) -> Resultado<()> {
        let mut vistos: Vec<&str> = Vec::new();
        for plugin in &self.interno.plugins {
            if vistos.contains(&plugin.nome.as_str()) {
                return Err(regra!("O plugin \"{}\" foi registrado duas vezes.", plugin.nome));
            }
            vistos.push(&plugin.nome);
        }
        let mut vistas: Vec<String> = Vec::new();
        for (completo, funcao) in self.funcoes() {
            if vistas.contains(&completo) {
                return Err(regra!("A função \"{completo}\" foi registrada duas vezes."));
            }
            let plugin = completo.split('.').next().unwrap_or_default();
            if !nome_valido(plugin) || !nome_valido(&funcao.nome) || completo.len() > MAXIMO_DO_NOME {
                return Err(regra!("Nome inválido: \"{completo}\". Plugin e função usam só letras sem acento, números e _, e juntos têm até {MAXIMO_DO_NOME} caracteres."));
            }
            if let Corpo::Semantica { agente, template } = &funcao.corpo {
                let com_nome = |e: Erro| regra!("{completo}: {e}");
                for parte in partes(template).map_err(com_nome)? {
                    if let Parte::Funcao(f) = parte {
                        self.funcao(f).map_err(com_nome)?;
                    }
                }
                self.resolver(&agente.funcoes).map_err(com_nome)?;
                self.motor_de(agente).map_err(com_nome)?;
            }
            vistas.push(completo);
        }
        Ok(())
    }
}

impl fmt::Debug for Kernel {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Kernel")
            .field("motores", &self.interno.motores.keys().collect::<Vec<_>>())
            .field("plugins", &self.interno.plugins)
            .field("pasta", &self.pasta)
            .finish_non_exhaustive()
    }
}

/// Monta um [`Kernel`]. Nada é conferido até [`construir`](Self::construir).
#[derive(Default)]
pub struct ConstrutorDoKernel {
    motores: BTreeMap<String, Arc<dyn Motor>>,
    plugins: Vec<Plugin>,
    filtros: Vec<Arc<dyn Filtro>>,
    pasta: Option<PathBuf>,
}

impl ConstrutorDoKernel {
    /// O motor principal: o de todo agente que não escolhe outro.
    pub fn motor(self, motor: impl Motor + 'static) -> Self {
        self.motor_chamado(MOTOR_PRINCIPAL, motor)
    }

    /// Mais um motor, para os agentes que o pedirem com [`Agente::motor`].
    pub fn motor_chamado(mut self, nome: impl Into<String>, motor: impl Motor + 'static) -> Self {
        self.motores.insert(nome.into(), Arc::new(motor));
        self
    }

    pub fn plugin(mut self, plugin: Plugin) -> Self {
        self.plugins.push(plugin);
        self
    }

    /// Mais um filtro. Rodam na ordem em que entram.
    pub fn filtro(mut self, filtro: impl Filtro + 'static) -> Self {
        self.filtros.push(Arc::new(filtro));
        self
    }

    /// Onde os agentes trabalham. Sem isto, a pasta atual do processo.
    pub fn pasta(mut self, pasta: impl Into<PathBuf>) -> Self {
        self.pasta = Some(pasta.into());
        self
    }

    /// Confere nomes, templates e referências e devolve o kernel pronto. Um kernel sem
    /// motor é válido: serve para as funções nativas e os templates.
    pub fn construir(self) -> Resultado<Kernel> {
        let interno = Interno {
            motores: self.motores,
            plugins: self.plugins,
            filtros: self.filtros,
        };
        let pasta = self.pasta.unwrap_or_else(|| PathBuf::from("."));
        let kernel = Kernel {
            interno: Arc::new(interno),
            pasta,
        };
        kernel.conferir()?;
        Ok(kernel)
    }
}
