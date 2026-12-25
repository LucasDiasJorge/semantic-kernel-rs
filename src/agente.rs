//! O agente: instruções, o formato da resposta, o modelo e o que ele pode usar.
//!
//! Por padrão ele não tem ferramenta nem função nenhuma: menos ferramentas são menos
//! tokens e menos chance de sair do papel.

use schemars::JsonSchema;
use serde_json::{Map, Value};

use crate::funcao::{schema_de, Funcao};

/// Quem faz. Monte uma vez e reuse: executar não muda o agente.
///
/// ```
/// use semantic_kernel_rs::prelude::*;
/// use schemars::JsonSchema;
/// use serde::Deserialize;
///
/// /// O parecer do revisor.
/// #[derive(Deserialize, JsonSchema)]
/// struct Parecer {
///     /// De 0 a 10; abaixo de 7 não deveria entrar.
///     nota: f64,
///     problemas: Vec<String>,
/// }
///
/// let revisor = Agente::novo("revisor")
///     .instrucoes("Você revisa código. Só aponte problema com um cenário concreto de falha.")
///     .ferramentas(["Read", "Glob", "Grep"])
///     .responde::<Parecer>();
/// ```
#[derive(Clone, Debug, Default)]
pub struct Agente {
    pub(crate) nome: String,
    pub(crate) instrucoes: String,
    pub(crate) motor: Option<String>,
    pub(crate) modelo: Option<String>,
    pub(crate) esforco: Option<String>,
    pub(crate) ferramentas: Vec<String>,
    pub(crate) funcoes: Vec<String>,
    pub(crate) mcp: Map<String, Value>,
    pub(crate) schema: Option<Value>,
}

impl Agente {
    pub fn novo(nome: impl Into<String>) -> Self {
        Self {
            nome: nome.into(),
            ..Default::default()
        }
    }

    pub fn nome(&self) -> &str {
        &self.nome
    }

    /// O prompt de sistema. Para um arquivo dentro do binário: `.instrucoes(include_str!("revisar.md"))`.
    pub fn instrucoes(mut self, texto: impl Into<String>) -> Self {
        self.instrucoes = texto.into();
        self
    }

    /// Qual motor usar, pelo nome dado em `ConstrutorDoKernel::motor_chamado`. Sem
    /// isto, o motor principal.
    pub fn motor(mut self, nome: impl Into<String>) -> Self {
        self.motor = Some(nome.into());
        self
    }

    /// O modelo, como o motor o chama (`haiku`, `sonnet`, `opus`, um id completo…).
    /// Sem isto, o padrão do motor.
    pub fn modelo(mut self, modelo: impl Into<String>) -> Self {
        self.modelo = Some(modelo.into());
        self
    }

    /// Quanto o modelo pensa antes de responder (`low`, `medium`, `high`…).
    pub fn esforco(mut self, esforco: impl Into<String>) -> Self {
        self.esforco = Some(esforco.into());
        self
    }

    /// As ferramentas do próprio motor, com os nomes do Claude Code: `Read`, `Glob`,
    /// `Grep`, `Edit`, `Write`, `Bash`, `WebFetch`…
    ///
    /// Com `Edit` ou `Write`, ele altera arquivos sem perguntar; com `Bash`, roda
    /// comandos. Para liberar só alguns: `Bash(npm test:*)` (só no Claude Code).
    pub fn ferramentas<S: Into<String>>(mut self, nomes: impl IntoIterator<Item = S>) -> Self {
        self.ferramentas.extend(nomes.into_iter().map(Into::into));
        self
    }

    /// As funções do kernel que o modelo pode chamar: `"clima"` (o plugin inteiro),
    /// `"clima.previsao"` (só ela) ou `"*"` (todas).
    pub fn funcoes<S: Into<String>>(mut self, nomes: impl IntoIterator<Item = S>) -> Self {
        self.funcoes.extend(nomes.into_iter().map(Into::into));
        self
    }

    /// Um servidor MCP de fora, só para este agente. A configuração é a do
    /// `.mcp.json`: `json!({ "command": "npx", "args": ["-y", "@playwright/mcp@latest"] })`.
    pub fn mcp(mut self, nome: impl Into<String>, config: Value) -> Self {
        self.mcp.insert(nome.into(), config);
        self
    }

    /// A resposta segue o formato de `T`. Os comentários `///` dos campos viram a
    /// descrição que o modelo lê. Leia com [`Resposta::ler`](crate::Resposta::ler).
    pub fn responde<T: JsonSchema>(self) -> Self {
        self.schema(schema_de::<T>())
    }

    /// O mesmo que [`responde`](Self::responde), com um JSON Schema escrito à mão.
    pub fn schema(mut self, schema: Value) -> Self {
        self.schema = Some(schema);
        self
    }

    /// Transforma o agente numa função: ela preenche o template com os argumentos e
    /// pede a ele. Assim um agente pode chamar outro.
    ///
    /// ```
    /// # use semantic_kernel_rs::prelude::*;
    /// let tradutor = Agente::novo("tradutor").instrucoes("Você traduz textos técnicos.").modelo("haiku");
    /// let plugin = Plugin::novo("texto")
    ///     .funcao(tradutor.como_funcao("traduzir", "Traduz um texto", "Traduza para {{idioma}}:\n\n{{texto}}"));
    /// ```
    pub fn como_funcao(
        self,
        nome: impl Into<String>,
        descricao: impl Into<String>,
        template: impl Into<String>,
    ) -> Funcao {
        Funcao::do_agente(self, nome.into(), descricao.into(), template.into())
    }
}
