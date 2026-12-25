//! O menor uso possível: `cargo run --example ola`.

use semantic_kernel_rs::prelude::*;

fn main() -> Resultado<()> {
    let kernel = Kernel::construtor().motor(ClaudeCode::novo()).construir()?;
    let resposta = kernel.perguntar(
        "Explique {{assunto}} em uma frase.",
        args! { "assunto" => "RAII em Rust" },
    )?;
    println!("{resposta}");
    Ok(())
}
