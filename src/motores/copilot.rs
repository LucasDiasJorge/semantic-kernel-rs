//! O GitHub Copilot CLI (`copilot`).
//!
//! O Copilot não tem prompt de sistema por opção, resposta por JSON Schema nem relatório
//! de custo. O pedido vai num texto só, com o schema dentro, e o kernel lê o JSON da
//! última mensagem. O `Uso` volta zerado.
//!
//! As ferramentas do agente têm os nomes do Claude Code; aqui só importa o que elas
//! permitem: sem `Edit`/`Write`, ele não escreve arquivos; sem `Bash`, não roda comandos.
//! Ler, ele sempre pode.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use super::{encurtar, localizar};
use crate::erro::{Erro, Resultado};
use crate::mcp::Mcp;
use crate::motor::{Contexto, Motor, Pedido, Resposta};
use crate::processo::{rodar, texto_do_caminho, PastaTemporaria};

const MOTOR: &str = "Copilot";

/// O motor do GitHub Copilot CLI. Precisa do `copilot` instalado e com login feito.
#[derive(Clone, Debug, Default)]
pub struct Copilot {
    executavel: Option<PathBuf>,
}

impl Copilot {
    /// Usa o `copilot` do PATH.
    pub fn novo() -> Self {
        Self::default()
    }

    /// Usa este executável (um `.js` roda com o `node`).
    pub fn em(executavel: impl Into<PathBuf>) -> Self {
        Self {
            executavel: Some(executavel.into()),
        }
    }
}

impl Motor for Copilot {
    fn executar(&self, pedido: &Pedido, ctx: &Contexto) -> Resultado<Resposta> {
        let instalar = "Instale com `npm install -g @github/copilot` e faça o login (`copilot` e depois /login).";
        let exe = localizar(MOTOR, "copilot", self.executavel.as_ref(), instalar)?;
        let pasta = PastaTemporaria::nova()?;
        // O Copilot pede quais ferramentas de cada servidor liberar, e o tipo de quem é um comando.
        let mcp = Mcp::preparar(pedido, ctx, &pasta, |servidor| {
            servidor.entry("tools").or_insert(json!(["*"]));
            servidor.entry("type").or_insert(json!("local"));
        })?;

        let mut cmd = comando(exe);
        cmd.args(argumentos(pedido, mcp.as_ref())).current_dir(&pedido.pasta);
        if mcp.is_some() {
            cmd.envs(Mcp::sem_proxy());
        }

        // Sem `-p`, o Copilot lê o pedido da entrada padrão: cabe qualquer tamanho (o
        // Windows só aceita 32 mil caracteres na linha de comando) e ninguém o vê no `ps`.
        let mut saida = String::new();
        let fim = rodar(&mut cmd, &pedido.num_texto_so(), ctx, |linha| {
            let t = linha.trim();
            if !t.is_empty() && !t.starts_with(['{', '}', '"', '[', ']', '`']) {
                ctx.progresso(&encurtar(t, 140));
            }
            saida.push_str(&linha);
            saida.push('\n');
        })?;
        if !fim.sucesso || saida.trim().is_empty() {
            return Err(Erro::motor(MOTOR, fim.descricao()));
        }
        Ok(Resposta::de_texto(saida.trim()))
    }
}

/// Os argumentos do `copilot`. Separado de `executar` para poder testar.
fn argumentos(p: &Pedido, mcp: Option<&Mcp>) -> Vec<String> {
    // Libera tudo e nega o que não pode: um pedido de permissão não teria quem o respondesse.
    // `--silent`: só a resposta, sem as estatísticas de uso no fim.
    let mut a: Vec<String> = vec!["--allow-all".into(), "--silent".into()];
    if let Some(modelo) = &p.modelo {
        a.extend(["--model".into(), modelo.clone()]);
    }
    if let Some(esforco) = &p.esforco {
        a.extend(["--reasoning-effort".into(), esforco.clone()]);
    }
    if !p.edita() {
        a.push("--deny-tool=write".into());
    }
    if !p.roda_comandos() {
        a.push("--deny-tool=shell".into());
    }
    if let Some(m) = mcp {
        a.extend([
            "--additional-mcp-config".into(),
            format!("@{}", texto_do_caminho(&m.arquivo)),
        ]);
    }
    a
}

/// Um script roda com o `node`. No Windows, o `.cmd` do npm chama um script: rodar o
/// script direto evita as regras de aspas do cmd.exe.
fn comando(exe: PathBuf) -> Command {
    let extensao = exe.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let script = match extensao.as_str() {
        "cmd" => script_do_atalho_npm(&exe),
        "js" | "mjs" => Some(exe.clone()),
        _ => None,
    };
    match script {
        Some(s) if s.extension().is_some_and(|e| e == "exe") => Command::new(s),
        Some(s) => {
            let mut c = Command::new("node");
            c.arg(s);
            c
        }
        None => Command::new(exe),
    }
}

fn script_do_atalho_npm(atalho: &Path) -> Option<PathBuf> {
    let texto = std::fs::read_to_string(atalho).ok()?;
    let inicio = texto.find("%dp0%\\node_modules\\")? + "%dp0%\\".len();
    let fim = texto[inicio..].find('"')? + inicio;
    // O atalho escreve o caminho com `\`: monta parte por parte, para valer em qualquer sistema.
    let relativo: PathBuf = texto[inicio..fim].split(['\\', '/']).collect();
    let caminho = atalho.parent()?.join(relativo);
    caminho.is_file().then_some(caminho)
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn quem_so_le_nao_escreve_nem_roda_comandos() {
        let kernel = Kernel::construtor().construir().unwrap();
        let a = argumentos(
            &kernel.pedido(&Agente::novo("a").ferramentas(["Read"]).modelo("gpt-x"), "m"),
            None,
        );
        for esperado in ["--allow-all", "--deny-tool=write", "--deny-tool=shell"] {
            assert!(a.iter().any(|x| x == esperado), "{esperado}: {a:?}");
        }
        assert!(a.windows(2).any(|w| w == ["--model", "gpt-x"]));

        let a = argumentos(
            &kernel.pedido(&Agente::novo("dev").ferramentas(["Edit", "Bash"]), "m"),
            None,
        );
        assert!(
            !a.iter().any(|x| x == "--deny-tool=write" || x == "--deny-tool=shell"),
            "{a:?}"
        );
    }

    #[test]
    fn atalho_npm_aponta_para_o_script() {
        let pasta = PastaTemporaria::nova().unwrap();
        let atalho = pasta
            .gravar(
                "copilot.cmd",
                "@ECHO off\r\n\"%_prog%\"  \"%dp0%\\node_modules\\@github\\copilot\\index.js\" %*\r\n",
            )
            .unwrap();
        let script = atalho
            .with_file_name("node_modules")
            .join("@github")
            .join("copilot")
            .join("index.js");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "").unwrap();
        assert_eq!(script_do_atalho_npm(&atalho).unwrap(), script);
        assert_eq!(comando(atalho).get_program(), "node");
    }
}
