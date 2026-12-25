#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod agente;
mod argumentos;
mod controle;
mod erro;
mod filtro;
mod funcao;
mod kernel;
mod mcp;
mod modelo;
mod motor;
mod motores;
mod processo;

pub use agente::Agente;
pub use argumentos::Argumentos;
pub use controle::Controle;
pub use erro::{Erro, Resultado};
pub use filtro::Filtro;
pub use funcao::{Funcao, Plugin, Vazio};
pub use kernel::{ConstrutorDoKernel, Kernel};
pub use motor::{Contexto, DefinicaoDeFuncao, Motor, Pedido, Resposta, Uso};
pub use motores::{ClaudeCode, Copilot};

/// Tudo o que se usa no dia a dia: `use semantic_kernel_rs::prelude::*;`.
pub mod prelude {
    pub use crate::{
        args, Agente, Argumentos, ClaudeCode, Contexto, Controle, Copilot, Erro, Filtro, Funcao, Kernel, Motor, Pedido,
        Plugin, Resposta, Resultado, Uso, Vazio,
    };
}
