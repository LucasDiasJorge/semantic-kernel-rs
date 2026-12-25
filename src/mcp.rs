//! O servidor MCP que mostra as funções do kernel ao modelo.
//!
//! O Claude Code e o Copilot rodam em outro processo: não têm como chamar uma closure
//! sua. O MCP é o protocolo que os dois já falam para usar ferramentas de fora. O kernel
//! sobe um servidor dentro do seu programa, só durante a execução, e passa o endereço:
//!
//! ```text
//! seu programa ── kernel ──► claude -p --mcp-config …
//!       ▲                        │
//!       └── 127.0.0.1:porta ◄────┘  tools/call clima-previsao
//! ```
//!
//! Só escuta em 127.0.0.1, numa porta sorteada, e exige um token sorteado por execução:
//! outro programa do mesmo computador não consegue chamar as suas funções.

use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use serde_json::{json, Map, Value};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::argumentos::{em_texto, Argumentos};
use crate::erro::{regra, Resultado};
use crate::motor::{Contexto, Pedido};
use crate::processo::{aleatorio, PastaTemporaria};

/// O nome do servidor. As ferramentas chegam ao Claude como `mcp__kernel__<função>`.
pub(crate) const NOME: &str = "kernel";

/// As versões do protocolo que este servidor atende (a parte de ferramentas é igual em todas).
const VERSOES: &[&str] = &["2025-06-18", "2025-11-25", "2025-03-26", "2024-11-05"];

/// Um dia, em milissegundos: na prática, sem limite. O padrão do Claude Code para um
/// servidor HTTP é de 60 s, e uma função que chama outro agente passa disso. Quem limita
/// o tempo é o prazo do `Controle`.
const ESPERA_POR_FUNCAO: u64 = 24 * 60 * 60 * 1000;

/// Um pedido maior que isto não é uma chamada de função.
const MAXIMO_DO_CORPO: u64 = 32 * 1024 * 1024;

/// O servidor no ar. Sai do ar no `Drop`, e as funções que ainda rodam são avisadas.
pub(crate) struct ServidorMcp {
    http: Arc<Server>,
    escuta: Option<JoinHandle<()>>,
    encerrado: Arc<AtomicBool>,
    porta: u16,
    token: String,
}

impl ServidorMcp {
    pub fn subir(ctx: &Contexto) -> Resultado<Self> {
        let http = Server::http("127.0.0.1:0").map_err(|e| regra!("Não consegui subir o servidor de funções: {e}"))?;
        let http = Arc::new(http);
        let porta = http.server_addr().to_ip().map(|a| a.port()).unwrap_or_default();
        let token = aleatorio()?;
        let encerrado = Arc::new(AtomicBool::new(false));
        let ctx = ctx.com_parada(encerrado.clone());

        let (ouvinte, autorizacao) = (http.clone(), format!("Bearer {token}"));
        let escuta = std::thread::spawn(move || {
            // `recv` devolve erro quando o `Drop` chama `unblock`.
            while let Ok(pedido) = ouvinte.recv() {
                // Uma thread por pedido: o modelo chama várias funções ao mesmo tempo, e
                // uma função pode demorar (se for outro agente, minutos).
                let (ctx, autorizacao) = (ctx.clone(), autorizacao.clone());
                std::thread::spawn(move || atender(pedido, &autorizacao, &ctx));
            }
        });
        Ok(Self {
            http,
            escuta: Some(escuta),
            encerrado,
            porta,
            token,
        })
    }

    /// A entrada deste servidor num `mcpServers`.
    fn config(&self) -> Value {
        json!({
            "type": "http",
            "url": format!("http://127.0.0.1:{}/mcp", self.porta),
            "headers": { "Authorization": format!("Bearer {}", self.token) },
            "timeout": ESPERA_POR_FUNCAO
        })
    }
}

impl Drop for ServidorMcp {
    fn drop(&mut self) {
        self.encerrado.store(true, Ordering::SeqCst);
        self.http.unblock();
        if let Some(t) = self.escuta.take() {
            let _ = t.join();
        }
    }
}

/// O que um motor precisa para dar MCP ao programa dele: o arquivo de configuração e,
/// se há funções, o servidor no ar. Guarde até o programa terminar.
pub(crate) struct Mcp {
    /// O `{"mcpServers": …}`. Vai em arquivo, e não na linha de comando, porque tem o
    /// token (qualquer usuário do computador vê a linha de comando dos outros).
    pub arquivo: PathBuf,
    pub servidores: Vec<String>,
    _no_ar: Option<ServidorMcp>,
}

impl Mcp {
    /// `None` se o agente não tem função nem servidor de fora. `ajustar` completa cada
    /// servidor com o que o programa pede a mais.
    pub fn preparar(
        pedido: &Pedido,
        ctx: &Contexto,
        pasta: &PastaTemporaria,
        ajustar: impl Fn(&mut Map<String, Value>),
    ) -> Resultado<Option<Self>> {
        let mut servidores = pedido.mcp.clone();
        let no_ar = if ctx.funcoes.is_empty() {
            None
        } else {
            Some(ServidorMcp::subir(ctx)?)
        };
        if let Some(s) = &no_ar {
            if servidores.insert(NOME.into(), s.config()).is_some() {
                return Err(regra!(
                    "O nome \"{NOME}\" é do servidor de funções: dê outro ao seu servidor MCP."
                ));
            }
        }
        if servidores.is_empty() {
            return Ok(None);
        }
        servidores
            .values_mut()
            .filter_map(Value::as_object_mut)
            .for_each(ajustar);
        let nomes = servidores.keys().cloned().collect();
        let arquivo = pasta.gravar("mcp.json", &json!({ "mcpServers": servidores }).to_string())?;
        Ok(Some(Self {
            arquivo,
            servidores: nomes,
            _no_ar: no_ar,
        }))
    }

    /// Para o programa falar com o servidor local direto, mesmo atrás de um proxy.
    pub fn sem_proxy() -> [(&'static str, String); 2] {
        let atual = std::env::var("NO_PROXY")
            .or_else(|_| std::env::var("no_proxy"))
            .unwrap_or_default();
        let valor = if atual.is_empty() {
            "127.0.0.1".to_string()
        } else {
            format!("{atual},127.0.0.1")
        };
        [("NO_PROXY", valor.clone()), ("no_proxy", valor)]
    }
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

fn atender(mut pedido: Request, autorizacao: &str, ctx: &Contexto) {
    let autorizado = pedido
        .headers()
        .iter()
        .any(|h| h.field.equiv("Authorization") && h.value.as_str() == autorizacao);
    let (status, corpo) = if !autorizado {
        (401, None)
    } else if *pedido.method() != Method::Post {
        // Sem GET: este servidor não manda mensagens por conta própria.
        (405, None)
    } else {
        let mut texto = String::new();
        match pedido.as_reader().take(MAXIMO_DO_CORPO).read_to_string(&mut texto) {
            Ok(_) => match serde_json::from_str::<Value>(&texto) {
                Ok(mensagem) => match responder(&mensagem, ctx) {
                    Some(resposta) => (200, Some(resposta)),
                    None => (202, None), // uma notificação não tem resposta
                },
                Err(_) => (400, Some(erro_rpc(&Value::Null, -32700, "JSON inválido"))),
            },
            Err(_) => (400, None),
        }
    };
    let json = Header::from_bytes("Content-Type", "application/json").expect("cabeçalho fixo e válido");
    let corpo = corpo.map(|c| c.to_string()).unwrap_or_default();
    // Se o programa desistiu de esperar, não há a quem responder.
    let _ = pedido.respond(Response::from_string(corpo).with_status_code(status).with_header(json));
}

// ---------------------------------------------------------------------------
// JSON-RPC
// ---------------------------------------------------------------------------

fn erro_rpc(id: &Value, codigo: i32, mensagem: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": codigo, "message": mensagem } })
}

/// A resposta de uma mensagem do cliente. `None` para notificação.
fn responder(mensagem: &Value, ctx: &Contexto) -> Option<Value> {
    let id = mensagem.get("id")?;
    let parametros = &mensagem["params"];
    let resultado = match mensagem["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let pedida = parametros["protocolVersion"].as_str().unwrap_or_default();
            json!({
                "protocolVersion": VERSOES.iter().find(|v| **v == pedida).unwrap_or(&VERSOES[0]),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "semantic-kernel-rs", "version": env!("CARGO_PKG_VERSION") }
            })
        }
        "ping" => json!({}),
        "tools/list" => {
            let ferramentas: Vec<Value> = ctx
                .funcoes()
                .into_iter()
                .map(|f| json!({ "name": f.nome, "description": f.descricao, "inputSchema": f.parametros }))
                .collect();
            json!({ "tools": ferramentas })
        }
        "tools/call" => chamar(parametros, ctx),
        outro => return Some(erro_rpc(id, -32601, &format!("método desconhecido: {outro}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": resultado }))
}

/// Um erro da função não derruba a execução: volta para o modelo, que pode corrigir os
/// argumentos ou seguir por outro caminho.
fn chamar(parametros: &Value, ctx: &Contexto) -> Value {
    let nome = parametros["name"].as_str().unwrap_or_default();
    let args = Argumentos::from(parametros["arguments"].as_object().cloned().unwrap_or_default());
    let resultado = catch_unwind(AssertUnwindSafe(|| ctx.chamar(nome, args)))
        .unwrap_or_else(|_| Err(regra!("a função {nome} entrou em pânico")));
    let (texto, erro) = match resultado {
        Ok(valor) => (em_texto(&valor), false),
        Err(e) => (e.to_string(), true),
    };
    json!({ "content": [{ "type": "text", "text": texto }], "isError": erro })
}

#[cfg(test)]
mod testes {
    use std::io::Write;
    use std::net::TcpStream;

    use super::*;
    use crate::prelude::*;

    fn contexto(funcoes: &[&str]) -> Contexto {
        let plugin = Plugin::novo("p")
            .funcao(Funcao::nativa("ok", "Diz oi", |_: Vazio| Ok("oi, ação")))
            .funcao(Funcao::nativa("falha", "Sempre falha", |_: Vazio| {
                Err::<(), _>("deu ruim".into())
            }))
            .funcao(Funcao::com_schema("panico", "", json!({"type": "object"}), |_| {
                panic!("de propósito")
            }));
        let kernel = Kernel::construtor().plugin(plugin).construir().unwrap();
        Contexto::novo(kernel, &Controle::novo()).com_funcoes(funcoes.iter().map(|f| f.to_string()).collect())
    }

    fn rpc(ctx: &Contexto, metodo: &str, params: Value) -> Value {
        responder(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": metodo, "params": params }),
            ctx,
        )
        .unwrap()
    }

    #[test]
    fn lista_so_as_funcoes_liberadas() {
        let r = rpc(&contexto(&["p.ok"]), "tools/list", json!({}));
        let nomes: Vec<&str> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(nomes, ["p-ok"]);
        assert_eq!(r["result"]["tools"][0]["inputSchema"]["type"], "object");
    }

    #[test]
    fn chamada_devolve_o_resultado_ou_o_erro() {
        let ctx = contexto(&["p.ok", "p.falha", "p.panico"]);
        let r = rpc(&ctx, "tools/call", json!({ "name": "p-ok", "arguments": {} }));
        assert_eq!(
            r["result"],
            json!({ "content": [{ "type": "text", "text": "oi, ação" }], "isError": false })
        );
        let r = rpc(&ctx, "tools/call", json!({ "name": "p-falha" }));
        assert_eq!(
            r["result"],
            json!({ "content": [{ "type": "text", "text": "deu ruim" }], "isError": true })
        );
        let r = rpc(&ctx, "tools/call", json!({ "name": "p-panico" }));
        assert_eq!(r["result"]["isError"], true);
    }

    #[test]
    fn funcao_nao_liberada_nao_roda() {
        let r = rpc(&contexto(&["p.ok"]), "tools/call", json!({ "name": "p-falha" }));
        assert_eq!(r["result"]["isError"], true);
        assert!(!r.to_string().contains("deu ruim"));
    }

    #[test]
    fn negocia_a_versao_e_ignora_notificacao() {
        let ctx = contexto(&[]);
        let versao =
            |v: &str| rpc(&ctx, "initialize", json!({ "protocolVersion": v }))["result"]["protocolVersion"].clone();
        assert_eq!(versao("2025-03-26"), "2025-03-26");
        assert_eq!(versao("2099-01-01"), VERSOES[0]);
        assert!(responder(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            &ctx
        )
        .is_none());
        assert_eq!(rpc(&ctx, "resources/list", json!({}))["error"]["code"], -32601);
    }

    #[test]
    fn uma_funcao_demorada_nao_e_cortada_pelo_programa() {
        let servidor = ServidorMcp::subir(&contexto(&["p.ok"])).unwrap();
        // O padrão do Claude Code para um servidor HTTP é de 60 s.
        assert_eq!(servidor.config()["timeout"], ESPERA_POR_FUNCAO);
    }

    /// Pelo HTTP de verdade: sem o token, ninguém chama; e o `Drop` tira do ar.
    #[test]
    fn exige_o_token_e_sai_do_ar() {
        let servidor = ServidorMcp::subir(&contexto(&["p.ok"])).unwrap();
        let endereco = format!("127.0.0.1:{}", servidor.porta);
        let enviar = |metodo: &str, autorizacao: &str| {
            let corpo = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"p-ok"}}"#;
            let mut c = TcpStream::connect(&endereco).unwrap();
            write!(c, "{metodo} /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: {autorizacao}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{corpo}", corpo.len()).unwrap();
            let mut resposta = String::new();
            c.read_to_string(&mut resposta).unwrap();
            resposta
        };
        let certo = format!("Bearer {}", servidor.token);
        assert!(enviar("POST", &certo).contains("oi, ação"));
        assert!(enviar("POST", "Bearer errado").starts_with("HTTP/1.1 401"));
        assert!(enviar("GET", &certo).starts_with("HTTP/1.1 405"));
        drop(servidor);
        // O `tiny_http` fecha a porta na thread dele: pode levar um instante.
        let fechou = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            TcpStream::connect(&endereco).is_err()
        });
        assert!(fechou, "a porta continua aberta");
    }
}
