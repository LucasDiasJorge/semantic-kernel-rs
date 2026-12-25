//! O tipo de erro único do kernel.
//!
//! Quem escreve uma função ou um filtro raramente precisa montar um `Erro` à mão:
//! um texto vira erro com `?` ou `.into()`.
//!
//! ```
//! # use semantic_kernel_rs::Resultado;
//! fn dividir(a: f64, b: f64) -> Resultado<f64> {
//!     if b == 0.0 {
//!         return Err("não dá para dividir por zero".into());
//!     }
//!     Ok(a / b)
//! }
//! # assert!(dividir(1.0, 0.0).is_err());
//! ```

use std::time::Duration;

/// Tudo o que pode dar errado numa execução.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Erro {
    /// Uso ou configuração errada, ou o erro que a sua função devolveu.
    #[error("{0}")]
    Regra(String),

    /// O motor não conseguiu responder (não instalado, sem login, falhou no meio).
    #[error("{motor}: {mensagem}")]
    Motor { motor: String, mensagem: String },

    /// O modelo respondeu, mas não no formato pedido.
    #[error("resposta fora do formato: {0}")]
    Formato(String),

    /// Um filtro barrou.
    #[error("barrado: {0}")]
    Barrado(String),

    /// Alguém chamou `Controle::parar`.
    #[error("a execução foi parada")]
    Parado,

    /// Passou do prazo do `Controle`.
    #[error("a execução passou do prazo de {0:?}")]
    Prazo(Duration),

    #[error("erro de arquivo: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON inválido: {0}")]
    Json(#[from] serde_json::Error),
}

/// Atalho: `Resultado<T>` em vez de `Result<T, Erro>`.
pub type Resultado<T> = Result<T, Erro>;

impl Erro {
    /// O erro de um motor. Para quem escreve o próprio [`Motor`](crate::Motor).
    pub fn motor(motor: impl Into<String>, mensagem: impl Into<String>) -> Self {
        Erro::Motor {
            motor: motor.into(),
            mensagem: mensagem.into(),
        }
    }

    /// Para um filtro recusar: `return Err(Erro::barrado("precisa de aprovação"))`.
    pub fn barrado(motivo: impl Into<String>) -> Self {
        Erro::Barrado(motivo.into())
    }
}

impl From<String> for Erro {
    fn from(texto: String) -> Self {
        Erro::Regra(texto)
    }
}

impl From<&str> for Erro {
    fn from(texto: &str) -> Self {
        Erro::Regra(texto.to_string())
    }
}

/// Cria um `Erro::Regra` com `format!`.
macro_rules! regra {
    ($($arg:tt)*) => { $crate::Erro::Regra(format!($($arg)*)) };
}
pub(crate) use regra;
