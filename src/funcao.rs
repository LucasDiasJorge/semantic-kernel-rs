//! Funções e plugins.
//!
//! Uma função é **nativa** (código Rust) ou **semântica** (um prompt). Quem chama não
//! precisa saber qual é: `kernel.invocar("plugin.funcao", args! {…})` serve para as
//! duas, e o modelo também pode chamar as duas.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::agente::Agente;
use crate::argumentos::Argumentos;
use crate::erro::{regra, Resultado};
use crate::modelo::{partes, Parte};

type Nativa = Arc<dyn Fn(Argumentos) -> Resultado<Value> + Send + Sync>;

#[derive(Clone)]
pub(crate) enum Corpo {
    Nativa(Nativa),
    Semantica { agente: Box<Agente>, template: String },
}

/// Algo que o kernel sabe fazer, com nome, descrição e parâmetros.
#[derive(Clone)]
pub struct Funcao {
    pub(crate) nome: String,
    pub(crate) descricao: String,
    pub(crate) parametros: Value,
    pub(crate) corpo: Corpo,
}

/// Para uma função que não recebe nada: `|_: Vazio| …`.
#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, Default)]
pub struct Vazio {}

impl Funcao {
    /// Uma função Rust. O tipo da entrada diz os parâmetros: os comentários `///` dos
    /// campos viram a descrição que o modelo lê, e um `Option` é opcional.
    ///
    /// ```
    /// use semantic_kernel_rs::prelude::*;
    /// use schemars::JsonSchema;
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize, JsonSchema)]
    /// struct Soma {
    ///     a: f64,
    ///     /// A segunda parcela
    ///     b: f64,
    /// }
    ///
    /// let somar = Funcao::nativa("somar", "Soma dois números", |s: Soma| Ok(s.a + s.b));
    /// ```
    pub fn nativa<E, S, F>(nome: impl Into<String>, descricao: impl Into<String>, f: F) -> Self
    where
        E: DeserializeOwned + JsonSchema,
        S: Serialize,
        F: Fn(E) -> Resultado<S> + Send + Sync + 'static,
    {
        Self::com_schema(nome, descricao, schema_de::<E>(), move |args| {
            let entrada = serde_json::from_value(args.into()).map_err(|e| regra!("argumentos inválidos: {e}"))?;
            Ok(serde_json::to_value(f(entrada)?)?)
        })
    }

    /// Uma função Rust com o JSON Schema dos parâmetros escrito à mão. Para quando os
    /// parâmetros só são conhecidos em tempo de execução.
    pub fn com_schema(
        nome: impl Into<String>,
        descricao: impl Into<String>,
        parametros: Value,
        f: impl Fn(Argumentos) -> Resultado<Value> + Send + Sync + 'static,
    ) -> Self {
        Self {
            nome: nome.into(),
            descricao: descricao.into(),
            parametros,
            corpo: Corpo::Nativa(Arc::new(f)),
        }
    }

    /// Uma função que é um prompt. Cada `{{variavel}}` do template é um parâmetro.
    /// Para escolher modelo, instruções ou formato da resposta, use [`Agente::como_funcao`].
    ///
    /// ```
    /// # use semantic_kernel_rs::prelude::*;
    /// let resumir = Funcao::semantica("resumir", "Resume um texto", "Resuma em {{frases}} frases:\n\n{{texto}}");
    /// ```
    pub fn semantica(nome: impl Into<String>, descricao: impl Into<String>, template: impl Into<String>) -> Self {
        let nome = nome.into();
        Self::do_agente(Agente::novo(&nome), nome, descricao.into(), template.into())
    }

    pub(crate) fn do_agente(agente: Agente, nome: String, descricao: String, template: String) -> Self {
        // Um template inválido aparece em `construir()`, que tem como devolver o erro.
        let mut campos = Map::new();
        for parte in partes(&template).unwrap_or_default() {
            if let Parte::Variavel(v) = parte {
                campos.insert(v.to_string(), json!({ "type": "string" }));
            }
        }
        let nomes: Vec<&String> = campos.keys().collect();
        let parametros = json!({ "type": "object", "required": nomes, "properties": campos });
        Self {
            nome,
            descricao,
            parametros,
            corpo: Corpo::Semantica {
                agente: Box::new(agente),
                template,
            },
        }
    }

    /// Uma função semântica escrita num Markdown, com os ajustes no cabeçalho:
    ///
    /// ```text
    /// ---
    /// descricao: Resume um texto
    /// modelo: haiku
    /// ---
    /// Resuma em {{frases}} frases:
    ///
    /// {{texto}}
    /// ```
    ///
    /// O cabeçalho é opcional e aceita `descricao`, `motor`, `modelo`, `esforco`,
    /// `ferramentas` e `funcoes` (as duas últimas, separadas por vírgula). Para um
    /// arquivo dentro do binário, use com `include_str!`.
    pub fn de_markdown(nome: impl Into<String>, markdown: &str) -> Resultado<Self> {
        let nome = nome.into();
        let markdown = markdown.replace("\r\n", "\n");
        let mut agente = Agente::novo(&nome);
        let mut descricao = String::new();
        let mut template = markdown.as_str();
        if let Some(resto) = markdown.strip_prefix("---\n") {
            let (cabecalho, corpo) = resto
                .split_once("\n---\n")
                .ok_or_else(|| regra!("{nome}.md: o cabeçalho não fecha com \"---\"."))?;
            template = corpo;
            for linha in cabecalho.lines().filter(|l| !l.trim().is_empty()) {
                let (chave, valor) = linha
                    .split_once(':')
                    .ok_or_else(|| regra!("{nome}.md: falta o \":\" em \"{linha}\"."))?;
                let valor = valor.trim();
                let lista = || valor.split(',').map(str::trim).filter(|v| !v.is_empty());
                agente = match chave.trim() {
                    "descricao" => {
                        descricao = valor.to_string();
                        agente
                    }
                    "motor" => agente.motor(valor),
                    "modelo" => agente.modelo(valor),
                    "esforco" => agente.esforco(valor),
                    "ferramentas" => agente.ferramentas(lista()),
                    "funcoes" => agente.funcoes(lista()),
                    outra => return Err(regra!("{nome}.md: não conheço \"{outra}\" no cabeçalho.")),
                };
            }
        }
        Ok(Self::do_agente(agente, nome, descricao, template.trim().to_string()))
    }

    pub fn nome(&self) -> &str {
        &self.nome
    }

    pub fn descricao(&self) -> &str {
        &self.descricao
    }

    /// O JSON Schema dos parâmetros.
    pub fn parametros(&self) -> &Value {
        &self.parametros
    }
}

impl fmt::Debug for Funcao {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let tipo = if matches!(self.corpo, Corpo::Nativa(_)) {
            "nativa"
        } else {
            "semântica"
        };
        write!(f, "Funcao({} {tipo})", self.nome)
    }
}

/// Um grupo de funções com um nome.
#[derive(Clone, Debug)]
pub struct Plugin {
    pub(crate) nome: String,
    pub(crate) funcoes: Vec<Funcao>,
}

impl Plugin {
    pub fn novo(nome: impl Into<String>) -> Self {
        Self {
            nome: nome.into(),
            funcoes: Vec::new(),
        }
    }

    pub fn funcao(mut self, funcao: Funcao) -> Self {
        self.funcoes.push(funcao);
        self
    }

    /// Lê uma pasta de prompts: o nome da pasta é o do plugin, e cada `<nome>.md` vira
    /// uma função (veja [`Funcao::de_markdown`]). Um `<nome>.json` ao lado é o JSON
    /// Schema da resposta dela.
    ///
    /// ```text
    /// prompts/texto/
    ///   resumir.md
    ///   classificar.md
    ///   classificar.json
    /// ```
    pub fn da_pasta(pasta: impl AsRef<Path>) -> Resultado<Self> {
        let pasta = pasta.as_ref();
        let no_arquivo = |caminho: &Path, e: std::io::Error| regra!("Não consegui ler {}: {e}", caminho.display());
        // `canonicalize` resolve "." e "..", que não têm nome.
        let inteira = pasta.canonicalize().map_err(|e| no_arquivo(pasta, e))?;
        let mut plugin = Self::novo(inteira.file_name().unwrap_or_default().to_string_lossy());

        let entradas = std::fs::read_dir(&inteira).map_err(|e| no_arquivo(pasta, e))?;
        let mut arquivos: Vec<_> = entradas.filter_map(|e| Some(e.ok()?.path())).collect();
        arquivos.retain(|a| a.extension().is_some_and(|e| e == "md"));
        arquivos.sort();
        for arquivo in arquivos {
            let nome = arquivo.file_stem().unwrap_or_default().to_string_lossy();
            let markdown = std::fs::read_to_string(&arquivo).map_err(|e| no_arquivo(&arquivo, e))?;
            let mut funcao = Funcao::de_markdown(nome, &markdown)?;
            let schema = arquivo.with_extension("json");
            if schema.is_file() {
                let texto = std::fs::read_to_string(&schema).map_err(|e| no_arquivo(&schema, e))?;
                let valor = serde_json::from_str(&texto).map_err(|e| regra!("{}: {e}", schema.display()))?;
                if let Corpo::Semantica { agente, .. } = &mut funcao.corpo {
                    agente.schema = Some(valor);
                }
            }
            plugin = plugin.funcao(funcao);
        }
        Ok(plugin)
    }
}

/// O JSON Schema de um tipo, sem o que só gastaria tokens.
pub(crate) fn schema_de<T: JsonSchema>() -> Value {
    let mut schema = schemars::schema_for!(T).to_value();
    if let Some(objeto) = schema.as_object_mut() {
        objeto.remove("$schema");
        objeto.remove("title");
    }
    schema
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn schema_sai_do_tipo_com_a_descricao_dos_campos() {
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct E {
            /// O nome da cidade
            cidade: String,
            dias: Option<u8>,
        }
        let s = schema_de::<E>();
        assert_eq!(s["type"], "object");
        assert_eq!(s["properties"]["cidade"]["description"], "O nome da cidade");
        assert_eq!(s["required"], json!(["cidade"]));
        assert!(s.get("$schema").is_none() && s.get("title").is_none());
        assert_eq!(schema_de::<Vazio>()["type"], "object");
    }

    #[test]
    fn variaveis_do_template_viram_parametros() {
        let f = Funcao::semantica("f", "", "{{b}} {{a}} {{b}} {{relogio.agora}}");
        assert_eq!(f.parametros["required"], json!(["a", "b"]));
    }

    #[test]
    fn markdown_com_cabecalho() {
        let f = Funcao::de_markdown(
            "f",
            "---\r\ndescricao: Resume: um texto\r\nmodelo: haiku\r\nferramentas: Read, Grep\r\n---\r\n\r\nResuma {{texto}}\r\n",
        )
        .unwrap();
        assert_eq!(f.descricao, "Resume: um texto");
        let Corpo::Semantica { agente, template } = &f.corpo else {
            panic!()
        };
        assert_eq!(
            (agente.modelo.as_deref(), template.as_str()),
            (Some("haiku"), "Resuma {{texto}}")
        );
        assert_eq!(agente.ferramentas, ["Read", "Grep"]);
        // Sem cabeçalho, o arquivo inteiro é o template.
        assert!(Funcao::de_markdown("f", "Só o {{prompt}}").is_ok());
    }

    #[test]
    fn cabecalho_errado_e_erro_que_diz_o_arquivo() {
        for md in [
            "---\nmodel: haiku\n---\nx",
            "---\nmodelo haiku\n---\nx",
            "---\nmodelo: haiku\nx",
        ] {
            assert!(
                Funcao::de_markdown("f", md).unwrap_err().to_string().contains("f.md"),
                "{md}"
            );
        }
    }
}
