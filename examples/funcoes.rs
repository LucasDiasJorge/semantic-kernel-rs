//! O modelo chama funções Rust deste programa: `cargo run --example funcoes`.

use schemars::JsonSchema;
use semantic_kernel_rs::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, JsonSchema)]
struct Busca {
    /// O código do pedido, ex.: "P-102"
    codigo: String,
}

#[derive(Serialize)]
struct Pedido {
    situacao: &'static str,
    dias_de_atraso: u32,
}

fn buscar(b: Busca) -> Resultado<Pedido> {
    // Aqui iria o seu banco. Um erro volta para o modelo, que decide o que fazer.
    match b.codigo.as_str() {
        "P-102" => Ok(Pedido {
            situacao: "em transporte",
            dias_de_atraso: 4,
        }),
        outro => Err(format!("não existe o pedido {outro}").into()),
    }
}

fn main() -> Resultado<()> {
    let kernel = Kernel::construtor()
        .motor(ClaudeCode::novo())
        .plugin(Plugin::novo("pedidos").funcao(Funcao::nativa("buscar", "Busca um pedido pelo código", buscar)))
        .plugin(Plugin::da_pasta(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/prompts/texto"
        ))?)
        .construir()?;

    let atendente = Agente::novo("atendente")
        .instrucoes("Você responde clientes de uma loja, em até três frases. Consulte os dados antes de responder. Nunca prometa uma data de entrega.")
        .modelo("haiku")
        .funcoes(["pedidos", "texto.classificar"]);

    let controle = Controle::novo().ao_progresso(|linha| eprintln!("· {linha}"));
    let mensagem = "Cadê o meu pedido P-102?? Classifique a mensagem antes de responder. E o P-999, chegou?";
    let resposta = kernel.executar_com(&atendente, mensagem, &controle)?;
    println!(
        "{}\n\nUS$ {:.4} em {:.1?}",
        resposta.texto, resposta.uso.custo_usd, resposta.duracao
    );
    Ok(())
}
