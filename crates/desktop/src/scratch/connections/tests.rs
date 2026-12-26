use super::*;
use Control::*;
use Field::*;

fn key() -> Control {
    Key(sound::Field(Secret::new("fixture-only".into())))
}

#[test]
fn named_choices_build_valid_connections_without_manual_fields() -> Result<()> {
    // The disposable profile keeps fixture keys in memory and never
    // starts a turn. Exercise the real authorization and settings checks.
    let mut app = Scratch::new()?;
    let original = app.active.plan.route.clone();
    for &service in services::SERVICES {
        app.connection(Choose(service))?;
        let spec = service.spec();
        assert!(!app.connections.looking_up());
        assert!(app.connections.key.is_empty());
        assert!(!app.connections.advanced);
        for &(model, _) in spec.models {
            app.connection(SelectModel(model.into()))?;
            let entry = app.connections.form()?;
            assert_eq!(entry.route.protocol, spec.protocol);
            assert_eq!(entry.route.provider, spec.id);
            assert_eq!(entry.route.model, model);
            assert_eq!(
                entry.route.endpoint.as_str(),
                service.endpoint(model, entry.route.transport)
            );
            assert_eq!(Service::recognize(&entry.route), service);
            assert!(entry.ordered);
            assert!(entry.route.check(true).is_err());
            assert!(app.connections.key.is_empty());
            app.connection(key())?;
            app.connection(Save)
                .unwrap_or_else(|e| panic!("{model} could not be saved: {e}"));
            assert_eq!(app.connections.list.last(), Some(&entry));
            for effort in service.effort(model) {
                app.connection(Set(Effort, (*effort).into()))?;
                let cfg = app.connections.form()?;
                cfg.generation.check_for(&cfg.route)?;
            }
        }
    }
    assert_eq!(app.active.plan.route, original);
    assert!(app.connections.list.len() > 30);
    Ok(())
}

#[test]
fn permission_and_model_switch_are_explicit_and_preserve_the_conversation() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("An unsent thought".into()))?;
    app.handle(Input::Setup)?;
    let call = app.active.call;
    let original = app.active.plan.clone();
    let id = original.revision;
    app.connection(Choose(Service::Claude))?;
    app.connection(SelectModel("claude-sonnet-4-6".into()))?;
    app.connection(Set(Effort, "medium".into()))?;
    app.connection(SelectModel("claude-sonnet-4-6".into()))?;
    assert_eq!(
        app.connections.form()?.generation.effort.as_deref(),
        Some("medium")
    );
    app.connection(key())?;
    assert!(app.connection(Use).is_err());
    assert!(app.connections.list.is_empty());
    assert!(!app.connections.key.is_empty());
    assert!(app.connection(AllowHosting(id)).is_err());
    app.connection(ReviewHosting(id))?;
    assert!(app.active.prompts.applied_local);
    // Cancel and re-open review.
    app.connection(ReviewHosting(id))?;
    assert!(app.connection(AllowHosting(id)).is_err());
    app.connection(ReviewHosting(id))?;
    app.connection(AllowHosting(id))?;
    assert!(!app.active.prompts.applied_local);
    assert_eq!(app.active.plan.route, original.route);
    let latest = app.active.plan.revision;
    assert_ne!(latest, id);
    app.db.run(move |h| {
        let mut prior = h.db.inspect(id)?;
        assert!(prior.local_only);
        prior.local_only = false;
        assert_eq!(prior, h.db.inspect(latest)?);
        Ok(())
    })?;
    app.connection(Use)?;
    let saved = app.connections.list[0].clone();
    assert!(app.connections.key.is_empty());
    assert_eq!(app.active.plan.route, saved.route);
    app.connection(SelectModel("claude-haiku-4-5".into()))?;
    assert_eq!(app.connections.form()?.generation.effort, None);
    app.connection(Use)?; // Identical provider, protocol and URL reuse the saved key.
    app.connection(Choose(Service::OpenAI))?;
    app.connection(SelectModel("gpt-5.4".into()))?;
    assert!(app.connection(Use).is_err());
    app.connection(key())?;
    app.connection(Use)?;
    app.connection(Choose(Service::Claude))?;
    assert_eq!(app.connections.form()?.route.model, "claude-haiku-4-5");
    app.connection(SelectModel("claude-sonnet-4-6".into()))?;
    assert_eq!(app.connections.form()?, saved);
    app.connection(Use)?;
    assert_eq!(app.active.plan.route, saved.route);
    assert_eq!(app.active.call, call);
    assert_eq!(app.active.plan.revision, latest);
    assert_eq!(app.composed(), "An unsent thought");
    assert!(!app.running());
    Ok(())
}

#[test]
fn review_cannot_publish_another_edit_or_weaken_a_private_instruction() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    let id = app.active.plan.revision;
    app.connection(Choose(Service::OpenAI))?;
    app.connection(SelectModel("gpt-5.4".into()))?;
    app.connection(ReviewHosting(id))?;
    app.prompt(prompts::Control::Toggle(prompts::Flag::Local, true))?;
    app.connection(AllowHosting(id))?;
    assert_eq!(app.active.prompts.tab, prompts::Tab::Presets);
    assert!(app.active.doc().local_only);
    assert_eq!(app.active.plan.revision, id);
    app.handle(Input::Save)?;
    app.prompt(prompts::Control::Show(prompts::Tab::Model))?;
    let next = app.active.plan.revision;
    assert_ne!(next, id);
    assert!(app.connection(ReviewHosting(next)).is_err());
    assert!(app.active.doc().local_only);
    assert!(app.active.prompts.applied_local);
    assert!(app.connections.list.is_empty());
    Ok(())
}

#[test]
fn choosing_a_new_destination_never_carries_a_pending_key() -> Result<()> {
    let mut app = Scratch::new()?;
    app.connection(Choose(Service::Gemini))?;
    app.connection(SelectModel("gemini-4-neon".into()))?;
    app.connection(key())?;
    app.connection(SelectModel("gemini-4-carbon".into()))?;
    assert!(app.connections.key.is_empty());
    app.connection(key())?;
    app.connection(Transport(h_call::prompt::Transport::HttpJson))?;
    assert!(app.connections.key.is_empty());
    assert!(
        app.connections
            .form()?
            .route
            .endpoint
            .path()
            .ends_with("/models/gemini-4-carbon:generateContent")
    );
    app.connection(key())?;
    app.connection(Choose(Service::Grok))?;
    assert!(app.connections.key.is_empty());
    app.connection(SelectModel("grok-4.6".into()))?;
    let mut custom = app.connections.form()?.route;
    custom.endpoint = "https://example.invalid/v1/chat/completions"
        .parse()
        .unwrap();
    assert_eq!(Service::recognize(&custom), Service::Custom);
    assert!(app.connection(SelectModel("gpt-5.4".into())).is_err());
    Ok(())
}

#[test]
fn a_saved_route_without_its_vault_entry_can_be_reauthorized_in_place() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    let original = app.active.plan.clone();
    app.connection(Choose(Service::OpenAI))?;
    app.connection(SelectModel("gpt-5.4".into()))?;
    app.connection(ReviewHosting(original.revision))?;
    app.connection(AllowHosting(original.revision))?;

    // Simulate importing a profile on a machine with an empty vault.
    let entry = app.connections.form()?;
    let restored = entry.clone();
    app.connections.list = app.db.run(move |h| {
        Connection::save(&mut h.db, &[restored])?;
        Connection::saved(&h.db)
    })?;
    for action in [Apply(0), Use] {
        assert!(app.connection(action).is_err());
        assert_eq!(app.active.plan.route, original.route);
    }
    app.connection(ManageKey)?;
    app.connection(key())?;
    app.connection(ManageKey)?;
    assert!(app.connections.key.is_empty());
    app.connection(ManageKey)?;
    app.connection(key())?;
    app.connection(Use)?;
    assert!(!app.connections.manage_key);
    assert!(app.connections.key.is_empty());
    assert_eq!(app.active.plan.route, entry.route);
    assert_eq!(app.connections.list, vec![entry]);
    Ok(())
}

#[test]
fn openrouter_catalog_is_explicit_anonymous_and_separate_from_authorization() -> Result<()> {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    let mut app = Scratch::new()?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = format!("http://{}/api/v1/models", listener.local_addr()?);
    app.db.run(move |h| {
        h.model_list_url = Some(endpoint.parse().unwrap());
        Ok(())
    })?;
    app.connection(Protocol("openrouter"))?;
    app.connection(Key(sound::Field(Secret::new("keep-private".into()))))?;
    app.connection(Set(Model, "fixture/unlisted".into()))?;
    app.connection(Upstreams("test/east, mirror".into()))?;
    app.connection(Zdr(true))?;
    assert!(!app.connections.looking_up());
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut headers = BufReader::new(stream.try_clone()?).lines();
        assert_eq!(headers.next().unwrap()?, "GET /api/v1/models HTTP/1.1");
        for line in headers {
            let line = line?.to_lowercase();
            if line.is_empty() {
                break;
            }
            assert!(
                !line.contains("authorization")
                    && !line.contains("keep-private")
                    && !line.contains("fixture/")
            );
        }
        let response=json!({"data":[
            {"id":"openrouter/auto"},{"id":"fixture/x:online"},{"id":"fixture/image","architecture":{"output_modalities":["image"]}},
            {"id":"fixture/text","name":"Short","pricing":{"prompt":"-1","completion":"0.000003"},"architecture":{"input_modalities":["text"]},"supported_parameters":[]},
            {"id":"fixture/r","name":"Relay\nExample","context_length":50000,
             "architecture":{"input_modalities":["text","image","video"],"output_modalities":["text"]},
             "supported_parameters":["tools"],"pricing":{"prompt":"0.000001","completion":"0.000004","input_cache_read":"0"}},
            {"id":"fixture/r"}
        ]}).to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
    });
    app.connection(LoadCatalog)?;
    let limit = Instant::now() + Duration::from_secs(4);
    while app.connections.looking_up() {
        assert!(Instant::now() < limit);
        app.poll()?;
        std::thread::sleep(Duration::from_millis(5));
    }
    server.join().unwrap()?;
    assert_eq!(app.connections.directory.models.len(), 2);
    assert_eq!(app.connections.form()?.route.model, "fixture/unlisted");
    let id = "fixture/r".to_string();
    assert!(app.connections.listed(&id)?.matches("relayexample"));
    assert!(app.connections.listed("fixture/text")?.prices.is_none());
    app.connection(Pick(id.clone()))?;
    assert!(app.connections.form()?.generation.prices.is_none());
    app.connection(CopyRates(id))?;
    app.connection(Save)?;
    assert!(app.connection(Apply(0)).is_err()); // Local-only preset never leaves the machine.
    app.connection(Edit(0))?;
    let cfg = app.connections.form()?;
    assert_eq!(cfg, app.connections.list[0]);
    let pp = cfg.generation.prices.unwrap();
    assert_eq!((pp.input, pp.output, pp.cache_read), (1., 4., Some(0.)));
    let policy = cfg.generation.router.unwrap();
    assert!(policy.zdr && policy.capabilities.unwrap().video);
    assert_eq!(policy.providers, ["test/east", "mirror"]);
    assert!(cfg.chat_video);
    assert!(
        app.connection(Set(Destination, "https://example.invalid/".into()))
            .is_err()
    );
    app.connection(Pick("fixture/text".into()))?;
    let text = app.connections.form()?;
    assert!(text.generation.prices.is_none());
    assert!(!text.chat_video);
    assert!(!text.generation.router.unwrap().capabilities.unwrap().tools);
    app.connection(Protocol("chat"))?;
    assert!(app.connections.form().is_err());
    Ok(())
}

#[test]
fn local_catalog_never_sends_the_form_key_or_mistakes_cloud_inference_for_local() -> Result<()> {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    for invalid in [
        "https://openai.invalid/v1/chat/completions",
        "http://127.0.0.1.evil.invalid/v1/chat/completions",
        "http://user@127.0.0.1/v1/chat/completions",
        "http://127.0.0.1/v1/chat/completions?key=redacted",
        "http://localhost/v1/responses",
        "http://127.0.0.1/elsewhere",
    ] {
        assert!(local_url(invalid).is_none(), "{invalid}");
    }
    assert_eq!(
        local_url("http://[::1]:11434/v1/responses")
            .unwrap()
            .as_str(),
        "http://[::1]:11434/v1/models"
    );
    let mut app = Scratch::new()?;
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    app.connection(Choose(Service::Ollama))?;
    assert!(app.connections.local_catalog());
    let endpoint = format!("http://{}/v1/chat/completions", server.local_addr()?);
    app.connection(Set(Destination, endpoint.clone()))?;
    app.connection(Set(Model, "not-yet-picked".into()))?;
    app.connection(Key(sound::Field(Secret::new("fixture-key".into()))))?;
    assert!(!app.connections.looking_up());
    let worker = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut c, _) = server.accept()?;
        c.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut headers = BufReader::new(c.try_clone()?).lines();
        assert_eq!(headers.next().unwrap()?, "GET /v1/models HTTP/1.1");
        for line in headers {
            let line = line?.to_lowercase();
            if line.is_empty() {
                break;
            }
            assert!(
                !line.contains("authorization")
                    && !line.contains("fixture-key")
                    && !line.contains("not-yet-picked")
            );
        }
        let response=serde_json::json!({"data":[{"id":"speech:8b"},{"id":"remote:cloud"},{"id":"speech:8b"},{"id":"line\nbreak"},{"id":7}]}).to_string();
        write!(
            c,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
    });
    app.connection(LoadCatalog)?;
    let limit = Instant::now() + Duration::from_secs(4);
    while app.connections.looking_up() {
        app.poll()?;
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.join().unwrap()?;
    assert_eq!(app.connections.directory.models.len(), 2);
    assert_eq!(app.connections.form()?.route.model, "not-yet-picked");
    app.connection(Pick("remote:cloud".into()))?;
    assert!(app.connections.form()?.route.check(true).is_err());
    app.connection(Pick("speech:8b".into()))?;
    assert_eq!(app.active.plan.route.provider, "script");
    app.connection(Save)?;
    app.connection(Apply(0))?;
    app.connection(Edit(0))?;
    let cfg = app.connections.form()?;
    assert_eq!(cfg.route.model, "speech:8b");
    assert_eq!(cfg.route.endpoint.as_str(), endpoint);
    assert!(cfg.generation.single_system);
    app.connection(Set(
        Destination,
        "https://example.invalid/v1/chat/completions".into(),
    ))?;
    assert!(app.connection(LoadCatalog).is_err());
    assert!(app.connection(Pick("speech:8b".into())).is_err());
    Ok(())
}
