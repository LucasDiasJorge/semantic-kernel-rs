//! O Claude Code em modo não interativo (`claude -p`).
//!
//! O CLI já sabe ler arquivos, editar e rodar comandos, respeita o `CLAUDE.md` da pasta
//! e usa o login que você já tem. A saída vem em `stream-json`, uma linha JSON por
//! evento: dá para mostrar o progresso ao vivo, e a última traz a resposta, o custo e os
//! tokens.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use super::{encurtar, localizar};
use crate::erro::{Erro, Resultado};
use crate::mcp::Mcp;
use crate::motor::{Contexto, Motor, Pedido, Resposta, Uso};
use crate::processo::{rodar, texto_do_caminho, PastaTemporaria};

const MOTOR: &str = "Claude Code";

/// O motor do Claude Code. Precisa do `claude` instalado e com login feito.
#[derive(Clone, Debug, Default)]
pub struct ClaudeCode {
    executavel: Option<PathBuf>,
}

impl ClaudeCode {
    /// Usa o `claude` do PATH.
    pub fn novo() -> Self {
        Self::default()
    }

    /// Usa este executável.
    pub fn em(executavel: impl Into<PathBuf>) -> Self {
        Self {
            executavel: Some(executavel.into()),
        }
    }
}

impl Motor for ClaudeCode {
    fn executar(&self, pedido: &Pedido, ctx: &Contexto) -> Resultado<Resposta> {
        let instalar = "Instale com `npm install -g @anthropic-ai/claude-code` e faça o login rodando `claude`.";
        let exe = localizar(MOTOR, "claude", self.executavel.as_ref(), instalar)?;
        let pasta = PastaTemporaria::nova()?;
        // O sistema vai por arquivo: sem problema de aspas e de tamanho na linha de comando.
        let sistema = pasta.gravar("sistema.md", &pedido.sistema)?;
        let mcp = Mcp::preparar(pedido, ctx, &pasta, |_| {})?;

        let mut cmd = Command::new(exe_direto(exe));
        cmd.args(argumentos(pedido, &sistema, mcp.as_ref()))
            .current_dir(&pedido.pasta);
        if mcp.is_some() {
            cmd.envs(Mcp::sem_proxy());
            // Uma função pode passar de 2 minutos. Sem isto, o Claude Code a deixaria em
            // segundo plano e responderia sem o resultado: aqui não há um turno seguinte.
            cmd.env("CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS", "0");
        }

        let mut resultado = None;
        let fim = rodar(&mut cmd, &pedido.mensagem, ctx, |linha| {
            let Ok(evento) = serde_json::from_str::<Value>(&linha) else {
                return;
            };
            if let Some(r) = ler_resultado(&evento) {
                resultado = Some(r);
            } else if let Some(frase) = descrever_evento(&evento) {
                ctx.progresso(&frase);
            }
        })?;
        resultado.unwrap_or_else(|| Err(Erro::motor(MOTOR, fim.descricao())))
    }
}

/// No Windows, o `npm install -g` cria um `claude.cmd` que chama o `claude.exe` de dentro
/// de `node_modules`. O `.exe` direto evita passar o JSON Schema, cheio de aspas, por um `.cmd`.
fn exe_direto(achado: PathBuf) -> PathBuf {
    if achado.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
        let dentro = achado
            .with_file_name("node_modules")
            .join("@anthropic-ai/claude-code/bin/claude.exe");
        if dentro.is_file() {
            return dentro;
        }
    }
    achado
}

/// Os argumentos do `claude`. Separado de `executar` para poder testar.
fn argumentos(p: &Pedido, sistema: &Path, mcp: Option<&Mcp>) -> Vec<String> {
    let mut a: Vec<String> = [
        // Não interativo: lê o pedido da entrada padrão, responde e sai.
        "-p",
        "--output-format",
        "stream-json",
        "--verbose", // exigido pelo stream-json no modo -p
        // Só os servidores MCP deste pedido: cada um do usuário custaria tokens de definição.
        "--strict-mcp-config",
        // Sem a lista de skills e comandos do usuário no contexto.
        "--disable-slash-commands",
        // Execução descartável: nada de sessão salva para retomar.
        "--no-session-persistence",
    ]
    .map(String::from)
    .into();
    let mut opcao = |nome: &str, valores: Vec<String>| {
        a.push(nome.into());
        a.extend(valores);
    };

    // Só as ferramentas do papel (vazio = nenhuma): menos definições, menos tokens.
    opcao(
        "--tools",
        vec![p
            .ferramentas
            .iter()
            .map(|f| sem_padrao(f))
            .collect::<Vec<_>>()
            .join(",")],
    );
    let servidores = mcp.map(|m| m.servidores.as_slice()).unwrap_or_default();
    let liberadas: Vec<String> = p
        .ferramentas
        .iter()
        .cloned()
        .chain(servidores.iter().map(|s| format!("mcp__{s}")))
        .collect();
    if !liberadas.is_empty() {
        opcao("--allowedTools", vec![liberadas.join(",")]);
    }
    // Quem edita aceita as edições sem perguntar (não há ninguém para responder).
    opcao(
        "--permission-mode",
        vec![if p.edita() { "acceptEdits" } else { "default" }.into()],
    );
    if !p.sistema.is_empty() {
        opcao("--append-system-prompt-file", vec![texto_do_caminho(sistema)]);
    }
    if let Some(modelo) = &p.modelo {
        opcao("--model", vec![modelo.clone()]);
    }
    if let Some(esforco) = &p.esforco {
        opcao("--effort", vec![esforco.clone()]);
    }
    if let Some(schema) = &p.schema {
        // A resposta final tem de seguir o schema: vem em `structured_output`.
        opcao("--json-schema", vec![schema.to_string()]);
    }
    if let Some(m) = mcp {
        opcao("--mcp-config", vec![texto_do_caminho(&m.arquivo)]);
    }
    a
}

/// "Bash(npm test:*)" → "Bash": `--tools` só aceita o nome; o padrão vale em `--allowedTools`.
fn sem_padrao(ferramenta: &str) -> &str {
    ferramenta.split('(').next().unwrap_or(ferramenta).trim()
}

/// Lê o evento final (`"type": "result"`). `None` para qualquer outro evento.
fn ler_resultado(v: &Value) -> Option<Resultado<Resposta>> {
    if v["type"] != "result" {
        return None;
    }
    let texto = v["result"].as_str().unwrap_or_default().to_string();
    if v["is_error"].as_bool().unwrap_or(false) {
        let motivo = if texto.is_empty() {
            v["subtype"].as_str().unwrap_or("erro desconhecido")
        } else {
            &texto
        };
        return Some(Err(Erro::motor(MOTOR, motivo)));
    }
    let n = |campo: &str| v["usage"][campo].as_u64().unwrap_or(0);
    let uso = Uso {
        custo_usd: v["total_cost_usd"].as_f64().unwrap_or(0.0),
        // Conta também o que veio do cache: é contexto que o modelo leu.
        tokens_entrada: n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens"),
        tokens_saida: n("output_tokens"),
    };
    let mut resposta = Resposta::de_texto(texto).com_uso(uso);
    resposta.estruturado = v.get("structured_output").filter(|s| !s.is_null()).cloned();
    Some(Ok(resposta))
}

/// Uma frase curta para quem acompanha, ou `None` se o evento não interessa.
fn descrever_evento(v: &Value) -> Option<String> {
    match v["type"].as_str()? {
        "system" if v["subtype"] == "init" => Some(format!("Sessão iniciada · {}", v["model"].as_str().unwrap_or("?"))),
        "assistant" => {
            let partes = v["message"]["content"].as_array()?;
            let frases: Vec<String> = partes.iter().filter_map(descrever_parte).collect();
            (!frases.is_empty()).then(|| frases.join(" · "))
        }
        _ => None,
    }
}

fn descrever_parte(parte: &Value) -> Option<String> {
    match parte["type"].as_str()? {
        "tool_use" => match parte["name"].as_str().unwrap_or("?") {
            "StructuredOutput" => Some("Entregando a resposta".into()),
            // A função do kernel já se anuncia quando roda (`Contexto::chamar`).
            nome if nome.starts_with(&format!("mcp__{}__", crate::mcp::NOME)) => None,
            nome => {
                // O detalhe mais útil de cada ferramenta: o arquivo, o padrão ou o comando.
                let detalhe = ["file_path", "pattern", "command", "path"]
                    .iter()
                    .find_map(|k| parte["input"][*k].as_str());
                Some(
                    format!("{nome} {}", encurtar(detalhe.unwrap_or(""), 90))
                        .trim()
                        .to_string(),
                )
            }
        },
        "text" => {
            let t = parte["text"].as_str()?.trim();
            (!t.is_empty()).then(|| encurtar(t, 140))
        }
        _ => None,
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::prelude::*;
    use serde_json::json;

    fn args_de(agente: Agente) -> Vec<String> {
        let kernel = Kernel::construtor().construir().unwrap();
        argumentos(&kernel.pedido(&agente, "m"), Path::new("s.md"), None)
    }

    fn valor<'a>(a: &'a [String], opcao: &str) -> Option<&'a str> {
        a.iter().position(|x| x == opcao).map(|i| a[i + 1].as_str())
    }

    #[test]
    fn agente_simples_nao_tem_ferramenta_nem_edita() {
        let a = args_de(Agente::novo("a"));
        assert_eq!(valor(&a, "--tools"), Some(""));
        assert_eq!(valor(&a, "--permission-mode"), Some("default"));
        for ausente in ["--allowedTools", "--model", "--json-schema", "--mcp-config"] {
            assert!(!a.iter().any(|x| x == ausente), "{ausente}");
        }
    }

    #[test]
    fn ferramentas_e_modelo_viram_opcoes() {
        let agente = Agente::novo("dev")
            .instrucoes("s")
            .modelo("opus")
            .esforco("high")
            .ferramentas(["Read", "Edit", "Bash(npm test:*)"]);
        let a = args_de(agente);
        assert_eq!(valor(&a, "--tools"), Some("Read,Edit,Bash"));
        assert_eq!(valor(&a, "--allowedTools"), Some("Read,Edit,Bash(npm test:*)"));
        assert_eq!(valor(&a, "--permission-mode"), Some("acceptEdits"));
        assert_eq!(
            (valor(&a, "--model"), valor(&a, "--effort")),
            (Some("opus"), Some("high"))
        );
    }

    #[test]
    fn le_o_evento_final() {
        let v = json!({
            "type": "result", "is_error": false, "total_cost_usd": 0.0123,
            "result": "{\"ok\":true}", "structured_output": {"ok": true},
            "usage": {"input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 50, "output_tokens": 30}
        });
        let r = ler_resultado(&v).unwrap().unwrap();
        assert_eq!(
            r.uso,
            Uso {
                custo_usd: 0.0123,
                tokens_entrada: 152,
                tokens_saida: 30
            }
        );
        assert_eq!(r.estruturado.unwrap()["ok"], true);
        assert!(ler_resultado(&json!({"type": "assistant"})).is_none());
    }

    #[test]
    fn erro_do_claude_vira_erro_com_o_motivo() {
        let v = json!({"type": "result", "is_error": true, "result": "Invalid API key"});
        assert_eq!(
            ler_resultado(&v).unwrap().unwrap_err().to_string(),
            "Claude Code: Invalid API key"
        );
        let v = json!({"type": "result", "is_error": true, "subtype": "error_max_turns"});
        assert!(ler_resultado(&v)
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("error_max_turns"));
    }

    #[test]
    fn descreve_ferramenta_com_o_arquivo() {
        let v = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "Read", "input": {"file_path": "src/main.rs"}},
            {"type": "tool_use", "name": "mcp__kernel__clima-previsao", "input": {}}
        ]}});
        assert_eq!(descrever_evento(&v).unwrap(), "Read src/main.rs");
        assert_eq!(encurtar("ação", 2), "aç…");
    }
}
