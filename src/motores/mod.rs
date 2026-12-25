//! Os motores que vêm com o crate. Os dois usam um programa já instalado e o login que
//! você já tem: não há chave de API para configurar.

mod claude;
mod copilot;

pub use claude::ClaudeCode;
pub use copilot::Copilot;

use std::path::PathBuf;

use crate::erro::{Erro, Resultado};
use crate::processo::no_path;

/// O programa escolhido, ou o do PATH.
fn localizar(motor: &str, nome: &str, escolhido: Option<&PathBuf>, como_instalar: &str) -> Resultado<PathBuf> {
    match escolhido {
        Some(p) if p.is_file() => Ok(p.clone()),
        Some(p) => Err(Erro::motor(motor, format!("o executável não existe: {}", p.display()))),
        None => {
            no_path(nome).ok_or_else(|| Erro::motor(motor, format!("não achei o `{nome}` no PATH. {como_instalar}")))
        }
    }
}

/// Corta em `max` caracteres (não bytes: acentos ocupam mais de um), numa linha só.
fn encurtar(texto: &str, max: usize) -> String {
    let uma_linha = texto.replace('\n', " ");
    if uma_linha.chars().count() <= max {
        return uma_linha;
    }
    uma_linha.chars().take(max).collect::<String>() + "…"
}
