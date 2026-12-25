# semantic-kernel-rs

Um *semantic kernel* em Rust: você registra funções, monta agentes e o kernel cuida do resto, que é montar o prompt, chamar o modelo, deixar o modelo chamar as suas funções e ler a resposta num tipo Rust.

A ideia é a do [Semantic Kernel](https://github.com/microsoft/semantic-kernel) do C#, mas este é um projeto independente, sem ligação com a Microsoft. O modelo é acessado pelo **Claude Code** ou pelo **GitHub Copilot CLI** que você já tem instalado, sem chave de API no seu programa. Para outro modelo, [traga o seu motor](#outro-motor-e-testes).

## Instalar

```sh
cargo add --git https://github.com/LucasDiasJorge/semantic-kernel-rs
cargo add serde --features derive   # para funções e respostas com tipo
cargo add schemars@1
```

Precisa do Rust 1.77 ou mais novo e do CLI do motor com login feito: `npm install -g @anthropic-ai/claude-code` ou `npm install -g @github/copilot`.

## Começar

```rust,no_run
use semantic_kernel_rs::prelude::*;

fn main() -> Resultado<()> {
    let kernel = Kernel::construtor().motor(ClaudeCode::novo()).construir()?;
    let texto = kernel.perguntar("Explique {{assunto}} em duas frases.", args! { "assunto" => "ownership" })?;
    println!("{texto}");
    Ok(())
}
```

## O modelo chama as suas funções

O tipo da entrada diz os parâmetros, e os comentários `///` viram a descrição que o modelo lê. Um erro da função volta para o modelo, que decide o que fazer.

```rust,no_run
use semantic_kernel_rs::prelude::*;
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Busca {
    /// O código do pedido, ex.: "P-102"
    codigo: String,
}

fn main() -> Resultado<()> {
    let pedidos = Plugin::novo("pedidos").funcao(Funcao::nativa(
        "situacao",
        "Diz a situação de um pedido",
        |b: Busca| Ok(format!("{}: em transporte", b.codigo)),
    ));
    let kernel = Kernel::construtor().motor(ClaudeCode::novo()).plugin(pedidos).construir()?;

    let atendente = Agente::novo("atendente")
        .instrucoes("Você responde clientes de uma loja. Consulte os dados antes de responder.")
        .funcoes(["pedidos"]);
    println!("{}", kernel.executar(&atendente, "Cadê o meu pedido P-102?")?.texto);
    Ok(())
}
```

A mesma função serve para o seu código (`kernel.invocar("pedidos.situacao", args! {…})`) e para um template (`{{pedidos.situacao}}`).

## Resposta num tipo Rust

```rust,no_run
use semantic_kernel_rs::prelude::*;
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Parecer {
    /// De 0 a 10. Abaixo de 7, não deveria entrar
    nota: f64,
    problemas: Vec<String>,
}

fn main() -> Resultado<()> {
    let kernel = Kernel::construtor().motor(ClaudeCode::novo()).pasta("../meu-projeto").construir()?;
    let revisor = Agente::novo("revisor")
        .instrucoes("Você revisa código. Só aponte problema com um cenário concreto de falha.")
        .ferramentas(["Read", "Glob", "Grep"]) // as do Claude Code; sem isto, nenhuma
        .responde::<Parecer>();
    let parecer: Parecer = kernel.executar(&revisor, "Revise src/pagamento.rs.")?.ler()?;
    println!("{} · {} problema(s)", parecer.nota, parecer.problemas.len());
    Ok(())
}
```

## Prompts em arquivos

Uma pasta vira um plugin, e cada `.md`, uma função. Um `.json` com o mesmo nome é o JSON Schema da resposta.

```text
prompts/texto/
  resumir.md          ---
  classificar.md      descricao: Resume um texto
  classificar.json    modelo: haiku
                      ---
                      Resuma em {{frases}} frases:

                      {{texto}}
```

```rust,no_run
# use semantic_kernel_rs::prelude::*;
# fn main() -> Resultado<()> {
let kernel = Kernel::construtor()
    .motor(ClaudeCode::novo())
    .plugin(Plugin::da_pasta("prompts/texto")?)
    .construir()?;
let resumo: String = kernel.invocar("texto.resumir", args! { "frases" => 2, "texto" => "…" })?;
# Ok(()) }
```

Para levar o prompt dentro do binário: `Funcao::de_markdown("resumir", include_str!("resumir.md"))`.

## Filtros

Código seu antes e depois de cada pedido ao modelo e de cada função: medir custo, pedir aprovação, mudar o prompt. Um erro barra.

```rust,no_run
# use semantic_kernel_rs::prelude::*;
struct Custo;
impl Filtro for Custo {
    fn depois_da_resposta(&self, pedido: &Pedido, resposta: &mut Resposta) -> Resultado<()> {
        println!("{}: US$ {:.4}", pedido.agente, resposta.uso.custo_usd);
        Ok(())
    }
}

# fn main() -> Resultado<()> {
let kernel = Kernel::construtor().motor(ClaudeCode::novo()).filtro(Custo).construir()?;
# Ok(()) }
```

## Acompanhar, parar e usar com tokio

`Controle` mostra o progresso, dá um prazo e para a execução com os processos filhos. A API é síncrona; num programa assíncrono, use `spawn_blocking` (o `Kernel` é barato de clonar):

```rust,ignore
let controle = Controle::novo().ao_progresso(|linha| println!("· {linha}")).prazo(Duration::from_secs(300));
let parar = controle.clone(); // parar.parar() em qualquer thread
let resposta = tokio::task::spawn_blocking(move || kernel.executar_com(&agente, "…", &controle)).await??;
```

## Outro motor, e testes

Um motor é um tipo com um método, ou uma closure. É assim que se liga uma API HTTP ou um modelo local, e que se testa sem gastar token:

```rust
use semantic_kernel_rs::prelude::*;

fn main() -> Resultado<()> {
    let kernel = Kernel::construtor()
        .motor(|pedido: &Pedido, _: &Contexto| Ok(Resposta::de_texto(format!("recebi: {}", pedido.mensagem))))
        .construir()?;
    assert_eq!(kernel.perguntar("oi, {{nome}}", args! { "nome" => "Ana" })?, "recebi: oi, Ana");
    Ok(())
}
```

Um motor próprio que aceita funções as lista com `ctx.funcoes()` e as roda com `ctx.chamar(nome, args)`. Vários motores convivem: `.motor_chamado("copilot", Copilot::novo())` e, no agente, `.motor("copilot")`.

## Para quem vem do C#

| Semantic Kernel | semantic-kernel-rs |
|---|---|
| `Kernel.CreateBuilder()` | `Kernel::construtor()` |
| `IChatCompletionService` | `Motor`: `ClaudeCode`, `Copilot` ou o seu |
| `[KernelFunction]` | `Funcao::nativa` |
| `KernelPlugin`, pasta de prompts | `Plugin`, `Plugin::da_pasta` |
| `KernelArguments` | `args! {…}` |
| `{{$variavel}}`, `{{plugin.funcao}}` | `{{variavel}}`, `{{plugin.funcao}}` |
| `FunctionChoiceBehavior.Auto()` | `Agente::funcoes([…])`, por um servidor MCP local |
| `ChatCompletionAgent` | `Agente` |
| Filtros | `Filtro` |
| `CancellationToken` | `Controle` |

## O que não tem

- **Motor de API HTTP** (Anthropic, OpenAI…): implemente `Motor`.
- **Embeddings e memória vetorial.**
- **Histórico de conversa**: cada execução começa do zero, só com o que o pedido leva.
- **Processos com etapas** (o Process Framework): encadeie as chamadas no seu código.

E dois cuidados:

- O `Copilot` foi conferido contra as opções do CLI 1.0.129, mas ainda não rodou com uma conta de verdade.
- `ferramentas(["Bash"])` deixa o modelo rodar comandos na sua máquina. Não há sandbox: libere só o que precisa, como `Bash(npm test:*)` (o filtro por comando só vale no Claude Code).

## Desenvolver

```sh
cargo test                                    # não chama modelo nenhum
cargo clippy --all-targets -- -D warnings
cargo run --example ola                       # estes usam o seu Claude Code
cargo run --example funcoes
```

O código começa em `src/kernel.rs`: ali estão o caminho de um pedido e o de uma função.

MIT.
