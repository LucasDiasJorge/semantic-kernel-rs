//! O template de prompt: `{{variavel}}` e `{{plugin.funcao}}`.
//!
//! - `{{texto}}` vira o argumento `texto`. Faltou o argumento? É erro, e não um
//!   buraco no prompt que ninguém percebe.
//! - `{{relogio.agora}}` chama a função, com os mesmos argumentos, e põe o resultado.
//! - `\{{` escreve `{{` de verdade.
//!
//! O valor de um argumento entra como texto e **não** é lido de novo como
//! template: um texto de usuário com `{{db.apagar}}` não chama nada.

use crate::erro::{regra, Resultado};

#[derive(Debug, PartialEq)]
pub(crate) enum Parte<'a> {
    Texto(&'a str),
    Variavel(&'a str),
    /// `plugin.funcao`
    Funcao(&'a str),
}

/// Quebra o template nas partes dele.
pub(crate) fn partes(modelo: &str) -> Resultado<Vec<Parte<'_>>> {
    let mut saida = Vec::new();
    let mut resto = modelo;
    while let Some(i) = resto.find("{{") {
        if resto[..i].ends_with('\\') {
            saida.push(Parte::Texto(&resto[..i - 1]));
            saida.push(Parte::Texto("{{"));
            resto = &resto[i + 2..];
            continue;
        }
        let Some(tamanho) = resto[i + 2..].find("}}") else {
            break;
        };
        let fim = i + 2 + tamanho + 2;
        let dentro = resto[i + 2..fim - 2].trim();
        if !parece_nome(dentro) {
            // Não é um marcador nosso (ex.: um trecho de JSON ou de Handlebars): fica como está.
            saida.push(Parte::Texto(&resto[..i + 2]));
            resto = &resto[i + 2..];
            continue;
        }
        saida.push(Parte::Texto(&resto[..i]));
        saida.push(match dentro.split_once('.') {
            None if nome_valido(dentro) => Parte::Variavel(dentro),
            Some((plugin, funcao)) if nome_valido(plugin) && nome_valido(funcao) => Parte::Funcao(dentro),
            _ => {
                return Err(regra!(
                    "Marcador inválido no template: {{{{{dentro}}}}}. Use {{{{variavel}}}} ou {{{{plugin.funcao}}}}, só com letras sem acento, números e _ (ou \\{{{{ para escrever as chaves)."
                ))
            }
        });
        resto = &resto[fim..];
    }
    saida.push(Parte::Texto(resto));
    saida.retain(|p| *p != Parte::Texto(""));
    Ok(saida)
}

/// Só letras, números, `_` e `.`: a intenção era um marcador, mesmo que com erro.
fn parece_nome(texto: &str) -> bool {
    !texto.is_empty() && texto.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

/// O nome vale para plugin, função e argumento? É o que os modelos aceitam como nome
/// de ferramenta e de parâmetro. Sem hífen: ele separa o plugin da função.
pub(crate) fn nome_valido(nome: &str) -> bool {
    !nome.is_empty()
        && !nome.starts_with(|c: char| c.is_ascii_digit())
        && nome.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn separa_texto_variavel_e_funcao() {
        let p = partes("Oi {{ nome }}, são {{relogio.agora}}.").unwrap();
        assert_eq!(
            p,
            [
                Parte::Texto("Oi "),
                Parte::Variavel("nome"),
                Parte::Texto(", são "),
                Parte::Funcao("relogio.agora"),
                Parte::Texto(".")
            ]
        );
    }

    #[test]
    fn chaves_que_nao_sao_marcador_ficam_como_estao() {
        for texto in [
            "{{#each itens}}",
            "{{\"a\": 1}}",
            "abre {{ e nunca fecha",
            "{{}}",
            "{ x }",
        ] {
            let junto: String = partes(texto)
                .unwrap()
                .iter()
                .map(|p| match p {
                    Parte::Texto(t) => *t,
                    outro => panic!("{texto}: {outro:?}"),
                })
                .collect();
            assert_eq!(junto, texto);
        }
    }

    #[test]
    fn marcador_depois_de_chaves_soltas_ainda_vale() {
        let p = partes("{{#if}} {{nome}}").unwrap();
        assert!(p.contains(&Parte::Variavel("nome")), "{p:?}");
    }

    #[test]
    fn barra_escapa() {
        let p = partes("use \\{{nome}}").unwrap();
        assert_eq!(p, [Parte::Texto("use "), Parte::Texto("{{"), Parte::Texto("nome}}")]);
    }

    #[test]
    fn nome_com_acento_ou_dois_pontos_e_erro_e_nao_silencio() {
        assert!(partes("{{descrição}}")
            .unwrap_err()
            .to_string()
            .contains("{{descrição}}"));
        assert!(partes("{{a.b.c}}").is_err());
    }
}
