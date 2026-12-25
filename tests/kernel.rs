//! O kernel de fora, como um projeto externo o usa, com motores de mentira.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use semantic_kernel_rs::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};

/// Um motor que devolve o que recebeu.
fn eco(p: &Pedido, _: &Contexto) -> Resultado<Resposta> {
    Ok(Resposta::de_texto(&p.mensagem))
}

#[derive(Deserialize, JsonSchema)]
struct Soma {
    a: i64,
    b: i64,
}

fn mat() -> Plugin {
    Plugin::novo("mat").funcao(Funcao::nativa("somar", "Soma", |s: Soma| Ok(s.a + s.b)))
}

#[test]
fn kernel_pode_ir_para_outras_threads() {
    fn exige<T: Send + Sync + Clone + 'static>() {}
    exige::<Kernel>();
    exige::<Agente>();
    exige::<Controle>();
    fn so_mandar<T: Send + Sync + 'static>() {}
    so_mandar::<Erro>();
}

#[test]
fn invoca_nativa_e_semantica_do_mesmo_jeito() {
    let texto = Plugin::novo("texto").funcao(Funcao::semantica("gritar", "", "{{t}}! São {{mat.somar}}."));
    let k = Kernel::construtor()
        .motor(eco)
        .plugin(mat())
        .plugin(texto)
        .construir()
        .unwrap();
    assert_eq!(k.invocar::<i64>("mat.somar", args! { "a" => 2, "b" => 3 }).unwrap(), 5);
    let s: String = k
        .invocar("texto.gritar", args! { "t" => "oi", "a" => 1, "b" => 1 })
        .unwrap();
    assert_eq!(s, "oi! São 2.");

    let e = k
        .invocar::<i64>("mat.somar", args! { "a" => "x" })
        .unwrap_err()
        .to_string();
    assert!(e.contains("argumentos inválidos"), "{e}");
    assert!(k
        .invocar::<i64>("mat.nada", args! {})
        .unwrap_err()
        .to_string()
        .contains("mat.nada"));
}

#[test]
fn valor_de_argumento_nao_e_lido_como_template() {
    let k = Kernel::construtor().motor(eco).plugin(mat()).construir().unwrap();
    assert_eq!(
        k.perguntar("{{t}}", args! { "t" => "{{mat.somar}} {{x}}" }).unwrap(),
        "{{mat.somar}} {{x}}"
    );
    assert!(k
        .perguntar("{{falta}}", args! {})
        .unwrap_err()
        .to_string()
        .contains("falta"));
}

#[test]
fn resposta_estruturada_sai_do_texto_e_vira_tipo() {
    #[derive(Deserialize, JsonSchema)]
    struct Parecer {
        nota: f64,
        achados: Vec<Achado>,
    }
    #[derive(Deserialize, JsonSchema)]
    struct Achado {
        arquivo: String,
    }
    let motor = |p: &Pedido, _: &Contexto| {
        assert!(p.num_texto_so().contains("JSON Schema"));
        Ok(Resposta::de_texto(
            "Pronto:\n{\"nota\": 6.5, \"achados\": [{\"arquivo\": \"a.rs\"}]}",
        ))
    };
    let k = Kernel::construtor().motor(motor).construir().unwrap();
    let p: Parecer = k
        .executar(&Agente::novo("r").responde::<Parecer>(), "revise")
        .unwrap()
        .ler()
        .unwrap();
    assert_eq!((p.nota, p.achados[0].arquivo.as_str()), (6.5, "a.rs"));

    let k = Kernel::construtor()
        .motor(|_: &Pedido, _: &Contexto| Ok(Resposta::de_texto("não sei")))
        .construir()
        .unwrap();
    let e = k
        .executar(&Agente::novo("r").responde::<Parecer>(), "revise")
        .unwrap_err();
    assert!(matches!(&e, Erro::Formato(m) if m.contains("não sei")), "{e}");
}

#[test]
fn o_modelo_so_chama_as_funcoes_do_agente() {
    let motor = |_: &Pedido, ctx: &Contexto| {
        let nomes: Vec<String> = ctx.funcoes().into_iter().map(|f| f.nome).collect();
        let soma = ctx.chamar("mat-somar", args! { "a" => 40, "b" => 2 });
        Ok(Resposta::de_texto(format!(
            "{nomes:?} {}",
            soma.map_or_else(|e| e.to_string(), |v| v.to_string())
        )))
    };
    let k = Kernel::construtor().motor(motor).plugin(mat()).construir().unwrap();
    let pedir = |a: Agente| k.executar(&a, "").unwrap().texto;
    assert_eq!(pedir(Agente::novo("a").funcoes(["mat"])), "[\"mat-somar\"] 42");
    assert_eq!(
        pedir(Agente::novo("a").funcoes(["*", "mat.somar"])),
        "[\"mat-somar\"] 42"
    );
    assert!(pedir(Agente::novo("a")).contains("não pode usá-la"));
    assert!(k
        .executar(&Agente::novo("a").funcoes(["nada"]), "")
        .unwrap_err()
        .to_string()
        .contains("nada"));
}

#[test]
fn progresso_do_motor_e_das_funcoes_chega_a_quem_acompanha() {
    let motor = |_: &Pedido, ctx: &Contexto| {
        ctx.progresso("pensando");
        ctx.chamar("mat-somar", args! { "a" => 1, "b" => 1 })?;
        Ok(Resposta::de_texto("pronto"))
    };
    let k = Kernel::construtor().motor(motor).plugin(mat()).construir().unwrap();
    let visto = Arc::new(Mutex::new(Vec::new()));
    let v = visto.clone();
    let controle = Controle::novo().ao_progresso(move |l| v.lock().unwrap().push(l.to_string()));
    k.executar_com(&Agente::novo("a").funcoes(["mat"]), "", &controle)
        .unwrap();
    assert_eq!(*visto.lock().unwrap(), ["pensando", "Função mat.somar"]);
}

#[test]
fn filtros_mudam_medem_e_barram() {
    #[derive(Default)]
    struct F(Arc<Mutex<f64>>);
    impl Filtro for F {
        fn antes_do_pedido(&self, p: &mut Pedido) -> Resultado<()> {
            p.mensagem.push_str(" [visto]");
            Ok(())
        }
        fn depois_da_resposta(&self, _: &Pedido, r: &mut Resposta) -> Resultado<()> {
            *self.0.lock().unwrap() += r.uso.custo_usd;
            Ok(())
        }
        fn antes_da_funcao(&self, funcao: &str, args: &mut Argumentos) -> Resultado<()> {
            if args.obter("a") == Some(&json!(0)) {
                return Err(Erro::barrado(format!("{funcao} com zero")));
            }
            args.inserir("b", 100);
            Ok(())
        }
        fn depois_da_funcao(&self, _: &str, r: &mut Value) -> Resultado<()> {
            *r = json!(r.as_i64().unwrap_or_default() + 1000);
            Ok(())
        }
    }
    let custo = Arc::new(Mutex::new(0.0));
    let motor = |p: &Pedido, _: &Contexto| {
        Ok(Resposta::de_texto(&p.mensagem).com_uso(Uso {
            custo_usd: 0.25,
            ..Default::default()
        }))
    };
    let k = Kernel::construtor()
        .motor(motor)
        .plugin(mat())
        .filtro(F(custo.clone()))
        .construir()
        .unwrap();
    assert_eq!(k.perguntar("oi", args! {}).unwrap(), "oi [visto]");
    k.perguntar("oi", args! {}).unwrap();
    assert_eq!(*custo.lock().unwrap(), 0.5);
    assert_eq!(
        k.invocar::<i64>("mat.somar", args! { "a" => 1, "b" => 1 }).unwrap(),
        1101
    );
    let e = k.invocar::<i64>("mat.somar", args! { "a" => 0, "b" => 1 }).unwrap_err();
    assert_eq!(e.to_string(), "barrado: mat.somar com zero");
}

#[test]
fn funcoes_que_se_chamam_sem_fim_param() {
    // Pelo modelo: a função libera ela mesma para o próprio agente.
    let motor = |_: &Pedido, ctx: &Contexto| {
        Ok(Resposta::de_texto(match ctx.chamar("p-laco", args! {}) {
            Ok(v) => v.as_str().unwrap_or_default().to_string(),
            Err(e) => e.to_string(),
        }))
    };
    let laco = Agente::novo("a").funcoes(["p.laco"]).como_funcao("laco", "", "de novo");
    let k = Kernel::construtor()
        .motor(motor)
        .plugin(Plugin::novo("p").funcao(laco))
        .construir()
        .unwrap();
    assert!(k
        .invocar::<String>("p.laco", args! {})
        .unwrap()
        .contains("laço sem fim"));

    // Pelo template: a função cita ela mesma.
    let laco = Funcao::semantica("laco", "", "{{p.laco}}");
    let k = Kernel::construtor()
        .motor(eco)
        .plugin(Plugin::novo("p").funcao(laco))
        .construir()
        .unwrap();
    assert!(k
        .invocar::<String>("p.laco", args! {})
        .unwrap_err()
        .to_string()
        .contains("laço sem fim"));
}

#[test]
fn parada_e_prazo_chegam_ao_motor() {
    let motor = |_: &Pedido, ctx: &Contexto| loop {
        ctx.conferir()?;
        std::thread::sleep(Duration::from_millis(5));
    };
    let k = Kernel::construtor().motor(motor).construir().unwrap();
    let controle = Controle::novo();
    let botao = controle.clone();
    let parar = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        botao.parar();
    });
    assert!(matches!(
        k.executar_com(&Agente::novo("a"), "", &controle),
        Err(Erro::Parado)
    ));
    parar.join().unwrap();
    let controle = Controle::novo().prazo(Duration::from_millis(50));
    assert!(matches!(
        k.executar_com(&Agente::novo("a"), "", &controle),
        Err(Erro::Prazo(_))
    ));
}

#[test]
fn construir_pega_os_erros_antes_de_gastar_token() {
    let erro = |c: semantic_kernel_rs::ConstrutorDoKernel| c.construir().unwrap_err().to_string();
    let com = |f: Funcao| Kernel::construtor().motor(eco).plugin(Plugin::novo("p").funcao(f));
    assert!(erro(Kernel::construtor().plugin(mat()).plugin(mat())).contains("duas vezes"));
    assert!(erro(com(Funcao::semantica("com-hifen", "", "x"))).contains("com-hifen"));
    assert!(erro(com(Funcao::semantica("f", "", "{{outro.nada}}"))).contains("outro.nada"));
    assert!(erro(com(Funcao::semantica("f", "", "{{ação}}"))).contains("ação"));
    assert!(erro(com(Agente::novo("a").motor("gpt").como_funcao("f", "", "x"))).contains("gpt"));
    assert!(erro(com(Agente::novo("a").funcoes(["nada"]).como_funcao("f", "", "x"))).contains("nada"));
    // Sem motor, só falha quando precisa dele.
    let k = Kernel::construtor().plugin(mat()).construir().unwrap();
    assert_eq!(
        k.renderizar("{{mat.somar}}", &args! { "a" => 1, "b" => 2 }).unwrap(),
        "3"
    );
    assert!(k
        .perguntar("oi", args! {})
        .unwrap_err()
        .to_string()
        .contains("não tem motor"));
}

#[test]
fn cada_agente_no_seu_motor_e_cada_kernel_na_sua_pasta() {
    let k = Kernel::construtor()
        .motor(|_: &Pedido, _: &Contexto| Ok(Resposta::de_texto("principal")))
        .motor_chamado("rapido", |p: &Pedido, _: &Contexto| {
            Ok(Resposta::de_texto(p.pasta.display().to_string()))
        })
        .construir()
        .unwrap();
    let rapido = Agente::novo("a").motor("rapido");
    assert_eq!(k.executar(&Agente::novo("a"), "").unwrap().texto, "principal");
    assert_eq!(k.na_pasta("/x").executar(&rapido, "").unwrap().texto, "/x");
    assert_eq!(k.executar(&rapido, "").unwrap().texto, ".");
}

#[test]
fn plugin_lido_de_uma_pasta() {
    let k = Kernel::construtor()
        .motor(|p: &Pedido, _: &Contexto| Ok(Resposta::de_json(json!({ "modelo": p.modelo, "schema": p.schema }))))
        .plugin(Plugin::da_pasta(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/prompts/texto")).unwrap())
        .construir()
        .unwrap();
    let nomes: Vec<String> = k.funcoes().map(|(nome, _)| nome).collect();
    assert_eq!(nomes, ["texto.classificar", "texto.resumir"]);
    let v: Value = k.invocar("texto.classificar", args! { "texto" => "x" }).unwrap();
    assert_eq!(
        (&v["modelo"], &v["schema"]["type"]),
        (&json!("haiku"), &json!("object"))
    );
    assert!(Plugin::da_pasta("nao/existe")
        .unwrap_err()
        .to_string()
        .contains("nao/existe"));
}
