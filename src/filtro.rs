//! Filtros: código seu antes e depois de cada pedido ao modelo e de cada função.
//!
//! Servem para registrar custo, pedir aprovação, mudar o prompt, recusar. Devolver um
//! erro barra: use [`Erro::barrado`](crate::Erro::barrado).

use serde_json::Value;

use crate::argumentos::Argumentos;
use crate::erro::Resultado;
use crate::motor::{Pedido, Resposta};

/// Implemente só o que precisa. Os filtros rodam na ordem em que foram registrados.
///
/// ```
/// use semantic_kernel_rs::prelude::*;
///
/// /// Ninguém apaga nada sem uma pessoa autorizar.
/// struct SemApagar;
///
/// impl Filtro for SemApagar {
///     fn antes_da_funcao(&self, funcao: &str, _: &mut Argumentos) -> Resultado<()> {
///         if funcao.starts_with("banco.apagar") {
///             return Err(Erro::barrado("apagar precisa de autorização"));
///         }
///         Ok(())
///     }
/// }
/// ```
#[allow(unused_variables)]
pub trait Filtro: Send + Sync {
    /// Antes de cada pedido a um motor. Pode mudar o pedido.
    fn antes_do_pedido(&self, pedido: &mut Pedido) -> Resultado<()> {
        Ok(())
    }

    /// Depois de cada resposta, já no formato pedido.
    fn depois_da_resposta(&self, pedido: &Pedido, resposta: &mut Resposta) -> Resultado<()> {
        Ok(())
    }

    /// Antes de cada função (`plugin.funcao`), chamada por você, por um template ou
    /// pelo modelo. Um erro aqui volta para o modelo, que pode tentar outro caminho.
    fn antes_da_funcao(&self, funcao: &str, args: &mut Argumentos) -> Resultado<()> {
        Ok(())
    }

    fn depois_da_funcao(&self, funcao: &str, resultado: &mut Value) -> Resultado<()> {
        Ok(())
    }
}
