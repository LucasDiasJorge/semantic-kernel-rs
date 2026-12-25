//! Acompanhar e parar uma execução.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub(crate) type Progresso = Arc<dyn Fn(&str) + Send + Sync>;

/// Progresso, parada e prazo. É barato de clonar, e os clones valem pelo mesmo:
/// deixe um com o botão "Parar" e passe o outro para a execução.
///
/// ```no_run
/// # use semantic_kernel_rs::prelude::*;
/// # use std::time::Duration;
/// # fn f(kernel: Kernel, agente: Agente) -> Resultado<()> {
/// let controle = Controle::novo()
///     .ao_progresso(|linha| println!("· {linha}"))
///     .prazo(Duration::from_secs(300));
/// let botao_parar = controle.clone();
/// std::thread::spawn(move || botao_parar.parar());
/// kernel.executar_com(&agente, "Revise o projeto.", &controle)?;
/// # Ok(()) }
/// ```
#[derive(Clone, Default)]
pub struct Controle {
    pub(crate) parada: Arc<AtomicBool>,
    pub(crate) progresso: Option<Progresso>,
    pub(crate) prazo: Option<Duration>,
}

impl Controle {
    pub fn novo() -> Self {
        Self::default()
    }

    /// Recebe uma frase curta por evento (ferramenta usada, texto do modelo). Pode
    /// ser chamada de mais de uma thread.
    pub fn ao_progresso(mut self, f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.progresso = Some(Arc::new(f));
        self
    }

    /// Quanto tempo cada execução pode levar, contando as funções que ela chamar.
    pub fn prazo(mut self, prazo: Duration) -> Self {
        self.prazo = Some(prazo);
        self
    }

    /// Para tudo o que usa este controle: o processo do motor e os filhos dele são
    /// encerrados, e a execução devolve [`Erro::Parado`](crate::Erro::Parado). Não
    /// tem volta: para rodar de novo, use um `Controle` novo.
    pub fn parar(&self) {
        self.parada.store(true, Ordering::SeqCst);
    }
}

impl fmt::Debug for Controle {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Controle")
            .field("parado", &self.parada)
            .field("prazo", &self.prazo)
            .finish_non_exhaustive()
    }
}
