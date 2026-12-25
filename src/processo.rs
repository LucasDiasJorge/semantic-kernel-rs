//! Rodar o programa de um motor: sem janela piscando, sem travar por pipe cheio e
//! parando de verdade (o processo e os filhos dele) quando pedem.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::erro::{regra, Resultado};
use crate::motor::Contexto;

/// De quanto em quanto tempo conferir se pediram para parar.
const INTERVALO: Duration = Duration::from_millis(100);
/// Quanto esperar o processo sair por bem antes de forçar.
const PACIENCIA: Duration = Duration::from_secs(2);

/// Como o processo terminou.
pub(crate) struct Fim {
    pub sucesso: bool,
    pub codigo: Option<i32>,
    pub stderr: String,
}

impl Fim {
    /// O que dizer quando o programa saiu sem responder.
    pub fn descricao(&self) -> String {
        let linhas: Vec<&str> = self.stderr.lines().collect();
        let codigo = self.codigo.map_or("nenhum".to_string(), |c| c.to_string());
        format!(
            "terminou sem resposta (código {codigo}). {}",
            linhas[linhas.len().saturating_sub(8)..].join("\n")
        )
        .trim()
        .to_string()
    }
}

/// Roda o comando até o fim, com `entrada` no stdin. `ao_ler` recebe cada linha do stdout.
pub(crate) fn rodar(
    cmd: &mut Command,
    entrada: &str,
    ctx: &Contexto,
    mut ao_ler: impl FnMut(String),
) -> Resultado<Fim> {
    ctx.conferir()?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: um app de janela que roda um programa de console faria
        // aparecer uma janela preta.
        std::os::windows::process::CommandExt::creation_flags(cmd, 0x0800_0000);
    }
    #[cfg(unix)]
    {
        // Um grupo só dele: dá para encerrar os filhos junto (o modelo pode estar rodando testes).
        std::os::unix::process::CommandExt::process_group(cmd, 0);
    }
    let programa = cmd.get_program().to_string_lossy().into_owned();
    let mut filho = cmd
        .spawn()
        .map_err(|e| regra!("Não consegui iniciar {programa}: {e}"))?;
    let pid = filho.id();
    let (stdin, stdout, stderr) = (filho.stdin.take(), filho.stdout.take(), filho.stderr.take());

    let (stderr, lido) = std::thread::scope(|s| {
        // A entrada e o stderr em threads: se o buffer de um pipe enchesse, os dois
        // processos travariam, um esperando o outro.
        s.spawn(move || {
            if let Some(mut stdin) = stdin {
                // Se o programa fechar a entrada antes do fim, a saída dele é que explica.
                let _ = stdin.write_all(entrada.as_bytes());
            }
        });
        let stderr = s.spawn(move || stderr.map(ler_tudo).unwrap_or_default());
        // O vigia encerra o processo se pedirem. Ele só vive enquanto o processo não foi
        // recolhido (`wait`, abaixo): até lá o PID não pode ser de outro.
        let (acabou, vigia) = channel::<()>();
        s.spawn(move || {
            let mut avisado: Option<Instant> = None;
            while let Err(RecvTimeoutError::Timeout) = vigia.recv_timeout(INTERVALO) {
                if ctx.conferir().is_err() {
                    match avisado {
                        None => {
                            encerrar(pid, false);
                            avisado = Some(Instant::now());
                        }
                        Some(quando) if quando.elapsed() > PACIENCIA => encerrar(pid, true),
                        Some(_) => {}
                    }
                }
            }
        });
        let lido = stdout.map_or(Ok(()), |o| ler_linhas(o, &mut ao_ler));
        let stderr = stderr.join().unwrap_or_default();
        drop(acabou);
        (stderr, lido)
    });

    // Fechou as saídas mas ainda não saiu? Continua dando para parar.
    let status = loop {
        if let Some(status) = filho.try_wait()? {
            break status;
        }
        if ctx.conferir().is_err() {
            encerrar(pid, true);
        }
        std::thread::sleep(INTERVALO / 4);
    };
    ctx.conferir()?;
    lido?;
    Ok(Fim {
        sucesso: status.success(),
        codigo: status.code(),
        stderr,
    })
}

/// Encerra o processo e tudo o que ele abriu.
fn encerrar(pid: u32, a_forca: bool) {
    #[cfg(windows)]
    let mut cmd = {
        let _ = a_forca; // o taskkill sem /F não encerra um programa de console
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid.to_string(), "/T", "/F"]);
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("kill");
        // O sinal vai para o grupo inteiro (o menos antes do número).
        c.args([if a_forca { "-KILL" } else { "-TERM" }, "--", &format!("-{pid}")]);
        c
    };
    // Se falhar, o processo já terminou.
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Lê linha a linha. Diferente de `BufRead::lines()`, uma linha que não é UTF-8 (o `cmd`
/// em português escreve na página 850) não interrompe a leitura.
fn ler_linhas(leitor: impl Read, mut ao_ler: impl FnMut(String)) -> io::Result<()> {
    let mut leitor = BufReader::new(leitor);
    let mut bytes = Vec::new();
    while leitor.read_until(b'\n', &mut bytes)? > 0 {
        let linha = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
        let linha = linha.strip_suffix(b"\r").unwrap_or(linha);
        ao_ler(String::from_utf8_lossy(linha).into_owned());
        bytes.clear();
    }
    Ok(())
}

fn ler_tudo(mut leitor: impl Read) -> String {
    let mut bytes = Vec::new();
    let _ = leitor.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Procura um programa no PATH (no Windows, com `.exe` e `.cmd`).
pub(crate) fn no_path(nome: &str) -> Option<PathBuf> {
    let extensoes: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
    let caminhos = std::env::var_os("PATH")?;
    std::env::split_paths(&caminhos)
        .flat_map(|dir| extensoes.iter().map(move |ext| dir.join(format!("{nome}{ext}"))))
        .find(|c| c.is_file())
}

/// Uma pasta que só o usuário atual lê e que some no fim (inclusive num erro).
pub(crate) struct PastaTemporaria(PathBuf);

impl PastaTemporaria {
    pub fn nova() -> Resultado<Self> {
        let pasta = std::env::temp_dir().join(format!("semantic-kernel-rs-{}", aleatorio()?));
        #[allow(unused_mut)]
        let mut criador = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut criador, 0o700);
        criador.create(&pasta)?;
        Ok(Self(pasta))
    }

    pub fn gravar(&self, nome: &str, texto: &str) -> Resultado<PathBuf> {
        let caminho = self.0.join(nome);
        std::fs::write(&caminho, texto)?;
        Ok(caminho)
    }
}

impl Drop for PastaTemporaria {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 128 bits aleatórios em hexadecimal.
pub(crate) fn aleatorio() -> Resultado<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| regra!("Sem números aleatórios do sistema: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// O caminho como texto, para um argumento.
pub(crate) fn texto_do_caminho(caminho: &Path) -> String {
    caminho.display().to_string()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn linha_que_nao_e_utf8_nao_interrompe_a_leitura() {
        let mut linhas = Vec::new();
        ler_linhas(&b"antes\r\nn\xe3o achei\r\n\nfim"[..], |l| linhas.push(l)).unwrap();
        assert_eq!(linhas, ["antes", "n\u{FFFD}o achei", "", "fim"]);
    }

    #[test]
    fn pasta_temporaria_some_no_fim() {
        let pasta = PastaTemporaria::nova().unwrap();
        let arquivo = pasta.gravar("a.txt", "x").unwrap();
        assert!(arquivo.is_file());
        drop(pasta);
        assert!(!arquivo.exists());
    }

    /// Os que precisam de um shell de verdade.
    #[cfg(unix)]
    mod com_processo {
        use super::*;
        use crate::{Controle, Erro, Kernel};

        fn contexto(controle: &Controle) -> Contexto {
            Contexto::novo(Kernel::construtor().construir().unwrap(), controle)
        }

        #[test]
        fn entrada_grande_nao_trava_com_a_saida_cheia() {
            let entrada = "linha\n".repeat(200_000);
            let mut n = 0;
            let fim = rodar(&mut Command::new("cat"), &entrada, &contexto(&Controle::novo()), |_| {
                n += 1
            })
            .unwrap();
            assert!(fim.sucesso);
            assert_eq!(n, 200_000);
        }

        /// O `sh` abre um neto que segura o stdout: sem encerrar o grupo inteiro, a leitura
        /// só acabaria em 30 s.
        #[test]
        fn prazo_encerra_os_filhos_tambem() {
            let inicio = Instant::now();
            let controle = Controle::novo().prazo(Duration::from_millis(300));
            let r = rodar(
                Command::new("sh").args(["-c", "sleep 30 & sleep 30"]),
                "",
                &contexto(&controle),
                |_| {},
            );
            assert!(matches!(r, Err(Erro::Prazo(_))));
            assert!(inicio.elapsed() < Duration::from_secs(5), "{:?}", inicio.elapsed());
        }

        #[test]
        fn quem_ignora_o_pedido_e_encerrado_a_forca() {
            let inicio = Instant::now();
            let controle = Controle::novo();
            let botao = controle.clone();
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "trap '' TERM; echo pronto; while :; do sleep 1; done"]);
            // Só pede para parar depois que o processo já está ignorando o sinal.
            let r = rodar(&mut cmd, "", &contexto(&controle), |_| botao.parar());
            assert!(matches!(r, Err(Erro::Parado)));
            assert!(inicio.elapsed() < Duration::from_secs(8), "{:?}", inicio.elapsed());
        }
    }
}
