//! Os argumentos de uma função: nome → valor.

use serde_json::{Map, Value};

/// O que uma função recebe. Monte com a macro [`args!`](crate::args).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Argumentos(Map<String, Value>);

impl Argumentos {
    pub fn novo() -> Self {
        Self::default()
    }

    /// Acrescenta um argumento (ou troca, se o nome já existe).
    pub fn com(mut self, nome: impl Into<String>, valor: impl Into<Value>) -> Self {
        self.inserir(nome, valor);
        self
    }

    pub fn inserir(&mut self, nome: impl Into<String>, valor: impl Into<Value>) {
        self.0.insert(nome.into(), valor.into());
    }

    pub fn obter(&self, nome: &str) -> Option<&Value> {
        self.0.get(nome)
    }

    /// O valor como texto, do jeito que ele entra num prompt: um texto vai sem
    /// aspas; o resto, em JSON.
    pub fn texto(&self, nome: &str) -> Option<String> {
        self.0.get(nome).map(em_texto)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Map<String, Value>> for Argumentos {
    fn from(mapa: Map<String, Value>) -> Self {
        Self(mapa)
    }
}

impl From<Argumentos> for Value {
    fn from(a: Argumentos) -> Self {
        Value::Object(a.0)
    }
}

/// Um JSON como texto para o prompt.
pub(crate) fn em_texto(valor: &Value) -> String {
    match valor {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        outro => outro.to_string(),
    }
}

/// Monta os [`Argumentos`](crate::Argumentos).
///
/// ```
/// use semantic_kernel_rs::args;
/// let a = args! { "cidade" => "Recife", "dias" => 3 };
/// assert_eq!(a.texto("dias").as_deref(), Some("3"));
/// assert!(args! {}.is_empty());
/// ```
#[macro_export]
macro_rules! args {
    ($($nome:expr => $valor:expr),* $(,)?) => {
        $crate::Argumentos::novo()$(.com($nome, $valor))*
    };
}
