//! Wire-shaped fixtures, no credentials or network.
use h_call::chat::{Stream, Terminal};
use serde_json::{Value, json};

fn events(mut stream: Stream, items: &[Value]) -> Stream {
    for value in items {
        for byte in format!("event: {}\r\ndata: {value}\r\n\r\n", value["type"]).as_bytes() {
            stream.feed(std::slice::from_ref(byte));
        }
    }
    stream
}
fn messages() -> Vec<Value> {
    vec![
        json!({"type":"message_start","message":{"type":"message","id":"m","role":"assistant","model":"test","usage":{"input_tokens":18,"output_tokens":1},"content":[]}}),
        json!({"type":"ping"}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"fixture-only"}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"private"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"speak","id":"s1","input":{}}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"text\":\"Good "}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"night 🌙\"}"}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","name":"stop_audio","id":"a","input":{}}}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"track\":2}"}}),
        json!({"type":"content_block_stop","index":2}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":35}}),
        json!({"type":"message_stop"}),
    ]
}
#[test]
fn anthropic_requires_coherent_complete_blocks_and_terminal() {
    let items = messages();
    let stream = events(Stream::anthropic(), &items[..8]);
    assert_eq!(stream.dialogue(), "Good ");
    let stream = events(stream, &items[8..]);
    assert_eq!(
        stream.usage().unwrap(),
        &json!({"input_tokens":18,"output_tokens":35})
    );
    assert_eq!(stream.model(), Some("test"));
    let r = stream.finish(|_, _| true);
    assert_eq!(r.terminal(), Terminal::Calls);
    assert_eq!(r.calls()[0].args["text"], "Good night 🌙");
    assert_eq!(r.calls()[1].args["track"], 2);
    assert!(!format!("{r:?}").contains("fixture-only"));
    for i in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14] {
        let mut bad = items.clone();
        bad.remove(i);
        let r = events(Stream::anthropic(), &bad).finish(|_, _| true);
        assert!(r.calls().is_empty(), "missing item {i}: {r:?}");
    }
    for (index, key, value) in [
        (11, "index", json!(1)),
        (12, "incomplete", json!(true)),
        (
            11,
            "delta",
            json!({"type":"input_json_delta","partial_json":"{\"track\":"}),
        ),
        (
            11,
            "delta",
            json!({"type":"input_json_delta","partial_json":"{\"track\":1,\"track\":2}"}),
        ),
        (
            10,
            "content_block",
            json!({"type":"tool_use","name":"stop_audio","id":"s1","input":{}}),
        ),
        (13, "delta", json!({"stop_reason":"end_turn"})),
        (13, "delta", json!({"stop_reason":"pause_turn"})),
    ] {
        let mut bad = items.clone();
        bad[index][key] = value;
        let r = events(Stream::anthropic(), &bad).finish(|_, _| true);
        assert_eq!(r.terminal(), Terminal::Invalid);
        assert!(r.calls().is_empty());
    }
}
#[test]
fn anthropic_preserves_partial_text_without_authorizing_an_effect() {
    let items = messages();
    let mut bad = items.clone();
    bad[6]["content_block"] = json!({"type":"text","text":""});
    bad[7]["delta"] = json!({"type":"text_delta","text":"the room "});
    bad[8]["delta"] = json!({"type":"text_delta","text":"is quiet"});
    for (reason, phase) in [
        ("max_tokens", Terminal::Length),
        ("refusal", Terminal::Refused),
    ] {
        bad[13]["delta"]["stop_reason"] = json!(reason);
        let r = events(Stream::anthropic(), &bad).finish(|_, _| true);
        assert_eq!(r.text(), "the room is quiet");
        assert!(r.calls().is_empty());
        assert_eq!(r.terminal(), phase);
    }
    bad[10] = json!({"type":"error","error":{"type":"overloaded_error"}});
    let r = events(Stream::anthropic(), &bad).finish(|_, _| true);
    assert_eq!(r.terminal(), Terminal::Invalid);
    assert_eq!(r.text(), "the room is quiet");
    let complete = json!({"type":"message","role":"assistant","content":[{"type":"tool_use","name":"off","input":{},"id":"call1"}],"stop_reason":"tool_use"});
    assert_eq!(
        Stream::anthropic_json(complete.to_string().as_bytes(), |_, _| true).terminal(),
        Terminal::Calls
    );
    assert_eq!(
        Stream::anthropic_json(complete.to_string().as_bytes(), |_, _| false).terminal(),
        Terminal::Invalid
    );
}

#[test]
fn generate_content_separates_thoughts_and_tool_proposals_and_needs_a_clean_finish() {
    let head = json!({"responseId":"test","modelVersion":"reported","candidates":[{"index":0,"content":{"role":"model","parts":[{"thought":true,"text":"quiet"},{"functionCall":{"name":"speak","args":{"text":"Hi 🌙"}},"thoughtSignature":"opaque"}]}}]});
    let more = json!({"responseId":"test","candidates":[{"index":0,"content":{"role":"model","parts":[{"functionCall":{"name":"off","args":{"trackID":2}}}]},"finishReason":"STOP"}]});
    let cost = json!({"usageMetadata":{"candidatesTokenCount":15,"thoughtsTokenCount":4,"promptTokenCount":10}});
    let s = events(Stream::gemini(), &[head.clone(), more.clone(), cost]);
    assert_eq!(s.usage().unwrap()["thoughtsTokenCount"], 4);
    assert_eq!(s.partial(), "");
    assert_eq!(s.dialogue(), "Hi 🌙");
    let r = s.finish(|_, _| true);
    assert_eq!(r.terminal(), Terminal::Calls);
    assert_ne!(r.calls()[0].id, r.calls()[1].id);
    assert_eq!(r.calls()[1].args, json!({"trackID":2}));
    assert!(!format!("{r:?}").contains("opaque"));
    assert_eq!(
        events(Stream::gemini(), std::slice::from_ref(&head))
            .finish(|_, _| true)
            .terminal(),
        Terminal::Invalid
    );
    for (reason, want) in [
        ("MAX_TOKENS", Terminal::Length),
        ("SAFETY", Terminal::Refused),
        ("MALFORMED_FUNCTION_CALL", Terminal::Invalid),
        ("OTHER", Terminal::Invalid),
        ("UNEXPECTED_TOOL_CALL", Terminal::Invalid),
    ] {
        let mut tail = more.clone();
        tail["candidates"][0]["finishReason"] = json!(reason);
        let r = events(Stream::gemini(), &[head.clone(), tail]).finish(|_, _| true);
        assert_eq!(r.terminal(), want);
        assert!(r.calls().is_empty());
    }
    for bad in [
        json!({"name":"off"}),
        json!({"name":"off","args":null}),
        json!({"name":"off","args":{},"partialArgs":[]}),
        json!({"name":"off","args":{},"willContinue":true}),
    ] {
        let mut tail = more.clone();
        tail["candidates"][0]["content"]["parts"][0]["functionCall"] = bad;
        let r = Stream::gemini_json(tail.to_string().as_bytes(), |_, _| true);
        assert!(r.calls().is_empty());
        assert_eq!(r.terminal(), Terminal::Invalid)
    }
    let mut mismatch = more.clone();
    mismatch["responseId"] = json!("different");
    assert!(
        events(Stream::gemini(), &[head, mismatch])
            .finish(|_, _| true)
            .calls()
            .is_empty()
    );
    assert!(
        events(Stream::gemini(), &[more.clone(), more])
            .finish(|_, _| true)
            .calls()
            .is_empty()
    );
    assert_eq!(
        Stream::gemini_json(br#"{"promptFeedback":{"blockReason":"SAFETY"}}"#, |_, _| {
            true
        })
        .terminal(),
        Terminal::Refused
    );
}

fn reasoning_before_speech() -> Vec<Value> {
    let private =
        json!({"type":"reasoning","id":"thought","encrypted_content":"opaque","summary":[]});
    let item = json!({"type":"function_call","id":"s","name":"speak","call_id":"a","arguments":"{\"text\":\"Good night 🌙\"}","status":"completed"});
    vec![
        json!({"type":"response.created","response":{"id":"r","model":"m"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"thought"}}),
        json!({"type":"response.output_item.done","output_index":0,"item":private}),
        json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"s","name":"speak","call_id":"a","arguments":""}}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"item_id":"s","delta":"{\"text\":\"Good ni"}),
        json!({"type":"response.function_call_arguments.done","output_index":1,"item_id":"s","arguments":item["arguments"]}),
        json!({"type":"response.output_item.done","output_index":1,"item":item}),
        json!({"type":"response.completed","response":{"id":"r","status":"completed","output":[private,item],"usage":{"output_tokens":8}}}),
    ]
}

#[test]
fn responses_speech_after_reasoning_progresses_only_when_first() {
    let e = reasoning_before_speech();
    let mut s = events(Stream::responses(), &e[..5]);
    assert_eq!(s.dialogue(), "Good ni");
    let partial = s.abort(false);
    assert_eq!(partial.failed_dialogue().as_deref(), Some("Good ni"));
    assert!(partial.calls().is_empty());
    s = events(Stream::responses(), &e[..6]);
    assert_eq!(s.dialogue(), "Good night 🌙");
    let whole = events(s, &e[6..]).finish(|n, _| n == "speak");
    assert_eq!(whole.terminal(), Terminal::Calls);
    assert_eq!(whole.calls().len(), 1);
    // Unknown prior item or a pending action must block the preview.
    for prev in [
        None,
        Some(
            json!({"type":"function_call","id":"b","call_id":"b","name":"switch","arguments":"{}"}),
        ),
    ] {
        let mut prefix = vec![e[0].clone()];
        if let Some(p) = prev {
            prefix.push(json!({"type":"response.output_item.added","output_index":0,"item":p}));
        }
        let s = events(events(Stream::responses(), &prefix), &e[3..7]);
        assert_eq!(s.dialogue(), "");
        assert!(s.abort(false).failed_dialogue().is_none());
    }
}

#[test]
fn stop_during_a_failed_responses_save_keeps_only_the_leading_dialogue() {
    let rows = reasoning_before_speech();
    for leading in [true, false] {
        let mut items = rows[..5].to_vec();
        if !leading {
            items[1]["item"] = json!({"type":"function_call","id":"switch","call_id":"b","name":"switch","arguments":"{}"});
            items[2]["item"] = items[1]["item"].clone();
        }
        // A network failure leaves the original output indices in the
        // pending receipt. Stop can arrive before that receipt commits.
        let pending = events(Stream::responses(), &items).abort(false);
        let receipt = Stream::cancelled_json(pending);
        assert_eq!(receipt.dialogue(), if leading { "Good ni" } else { "" });
        assert_eq!(receipt.fragments()[&1].name, "speak");
        assert!(receipt.finish(|_, _| true).calls().is_empty());
    }
}

#[test]
fn responses_sealed_items_cannot_change_target_or_receive_another_delta() {
    let e = reasoning_before_speech();
    for variant in 0..11 {
        let mut v = e.clone();
        match variant {
            0 => v[5]["item_id"] = json!("other"),
            1 => v[5]["name"] = json!("switch"),
            2 => v[6]["item"]["arguments"] = json!("{\"text\":\"Good night 🌙!\"}"),
            3 => v[6]["item"]["call_id"] = json!("other"),
            4 => v[6]["item"]["status"] = json!("incomplete"),
            5 => v[7]["response"]["output"][1]["id"] = json!("b"),
            6 => {
                v[7]["response"]["output"][1]["arguments"] = json!("{\"text\":\"Good night 🌙\"} ")
            }
            7 => v.insert(6, e[4].clone()),
            8 => v.insert(7, e[6].clone()),
            9 => v[7]["response"]["output"][0]["id"] = json!("s"),
            _ => {
                v.remove(7);
            }
        }
        let r = events(Stream::responses(), &v).finish(|_, _| true);
        assert!(r.calls().is_empty(), "case {variant}");
        assert_eq!(r.terminal(), Terminal::Invalid, "case {variant}");
    }
}

#[test]
fn responses_completion_cannot_replace_a_streamed_refusal_with_a_tool_grant() {
    let part = json!({"type":"refusal","refusal":"no"});
    let message = json!({"type":"message","role":"assistant","id":"m","content":[part]});
    let start = json!({"type":"response.created","response":{"id":"r"}});
    let added = json!({"type":"response.output_item.added","output_index":0,
        "item":{"type":"message","role":"assistant","id":"m","content":[]}});
    let call = json!({"type":"function_call","id":"s","call_id":"a","name":"switch","arguments":"{}","status":"completed"});
    let replacement = json!({"type":"message","role":"assistant","id":"m",
        "content":[{"type":"output_text","text":"replacement"}]});
    for refusal in [
        json!({"type":"response.refusal.delta","item_id":"m","output_index":0,"content_index":0,"delta":"no"}),
        json!({"type":"response.refusal.done","item_id":"m","output_index":0,"content_index":0,"refusal":"no"}),
        json!({"type":"response.content_part.added","item_id":"m","output_index":0,"content_index":0,"part":part}),
        json!({"type":"response.content_part.done","item_id":"m","output_index":0,"content_index":0,"part":part}),
        json!({"type":"response.output_item.added","output_index":0,"item":message}),
        json!({"type":"response.output_item.done","output_index":0,"item":message}),
        json!({"type":"response.in_progress","response":{"id":"r","output":[message]}}),
    ] {
        // Exercise both a rewritten message and a malformed snapshot that
        // drops the previously announced message altogether.
        for output in [json!([replacement, call]), json!([call])] {
            let mut rows = vec![start.clone()];
            if refusal["type"] != "response.output_item.added" {
                rows.push(added.clone());
            }
            rows.push(refusal.clone());
            rows.push(
                json!({"type":"response.completed","response":{"id":"r","status":"completed",
                "output":output,"usage":{"output_tokens":7}}}),
            );
            let mut socket = Stream::responses();
            for row in &rows {
                socket.response_frame(row.to_string().as_bytes());
            }
            for s in [socket, events(Stream::responses(), &rows)] {
                assert_eq!(s.usage(), Some(&json!({"output_tokens":7})));
                let r = s.finish(|_, _| true);
                assert_eq!(r.terminal(), Terminal::Refused, "{refusal}");
                assert!(r.calls().is_empty());
                assert!(r.text().is_empty());
                assert!(r.failed_dialogue().is_none());
            }
        }
    }
}

#[test]
fn responses_partial_terminal_retains_received_dialogue_without_executing_anything() {
    for (status, terminal) in [
        ("incomplete", Terminal::Length),
        ("failed", Terminal::Provider),
    ] {
        let mut r = reasoning_before_speech()[7]["response"].clone();
        r["status"] = json!(status);
        r["incomplete_details"] = json!({"reason":"max_output_tokens"});
        r["output"][1]["status"] = json!("incomplete");
        r["output"][1]["arguments"] = json!("{\"text\":\"Good ni");
        let partial = Stream::responses_json(r.to_string().as_bytes(), |_, _| true);
        assert_eq!(partial.terminal(), terminal);
        assert!(partial.calls().is_empty());
        assert_eq!(partial.failed_dialogue().as_deref(), Some("Good ni"));
        r["output"] = json!([{"type":"message","status":"incomplete","role":"assistant","content":[{"type":"output_text","text":"Beginning"}]}]);
        let text = Stream::responses_json(r.to_string().as_bytes(), |_, _| true);
        assert_eq!(text.text(), "Beginning");
        assert_eq!(text.terminal(), terminal);
        assert!(text.calls().is_empty());
    }
}

#[test]
fn chat_vendor_failure_codes_are_receipts_not_action_authority() {
    for (status, expected) in [
        ("sensitive", Terminal::Refused),
        ("model_context_window_exceeded", Terminal::Length),
        ("network_error", Terminal::Provider),
    ] {
        let data = json!({"tool_calls":[{"index":0,"id":"x","type":"function","function":{"name":"switch","arguments":"{}"}}]});
        let queued = json!({"choices":[{"message":data,"finish_reason":status}],"usage":{"total_tokens":80}});
        let mut stream = Stream::default();
        let delta =
            json!({"choices":[{"delta":data,"finish_reason":status}],"usage":{"total_tokens":80}});
        stream.feed(format!("data: {delta}\n\ndata: [DONE]\n\n").as_bytes());
        for received in [
            Stream::complete(queued.to_string().as_bytes(), |_, _| true),
            stream.finish(|_, _| true),
        ] {
            assert_eq!(received.terminal(), expected);
            assert!(received.calls().is_empty());
        }
    }
}

#[test]
fn chat_calls_require_one_completion_and_an_assistant() {
    let call =
        json!({"index":0,"id":"a","type":"function","function":{"name":"switch","arguments":"{}"}});
    let head = json!({"id":"one","choices":[{"delta":{"role":"assistant","tool_calls":[call]}}]});
    let tail = json!({"id":"one","choices":[{"delta":{},"finish_reason":"tool_calls"}]});
    for start in [Stream::default, Stream::openrouter] {
        let finish = |rows: &[Value]| {
            let mut s = events(start(), rows);
            s.feed(b"data: [DONE]\n\n");
            s.finish(|_, _| true)
        };
        let valid = [head.clone(), tail.clone()];
        assert_eq!(finish(&valid).terminal(), Terminal::Calls);
        for id in [json!("two"), json!(" "), json!(1)] {
            let mut wrong = valid.clone();
            wrong[1]["id"] = id;
            let r = finish(&wrong);
            assert_eq!(r.terminal(), Terminal::Invalid);
            assert!(r.calls().is_empty());
        }
        let mut wrong = valid.clone();
        wrong[1]["choices"][0]["delta"]["role"] = json!("user");
        assert_eq!(finish(&wrong).terminal(), Terminal::Invalid);
        let receipt = json!({"id":"two","choices":[],"usage":{"total_tokens":5}});
        assert_eq!(
            finish(&[head.clone(), tail.clone(), receipt]).terminal(),
            Terminal::Invalid
        );
    }
    let row = json!({"choices":[{"message":{"role":"tool","tool_calls":[call]},"finish_reason":"tool_calls"}]});
    let bytes = row.to_string();
    for r in [
        Stream::complete(bytes.as_bytes(), |_, _| true),
        Stream::openrouter_json(bytes.as_bytes(), |_, _| true),
    ] {
        assert_eq!(r.terminal(), Terminal::Invalid);
        assert!(r.calls().is_empty());
    }
}

#[test]
fn chat_failure_keeps_accepted_text_and_merges_only_safe_receipts() {
    let head = json!({"choices":[{"delta":{"content":"Keep this."}}]});
    let echo = json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"speak","arguments":"{\"text\":\"error-secret\"}"}}]});
    let bill = json!({"choices":[],"usage":{
        "total_tokens":23,
        "completion_tokens_details":{"reasoning_tokens":4,"message":"error-secret"},
        "input_tokens_details":{"cached_tokens":0},
        "prompt_tokens_details":{"cached_tokens":"error-secret"},
        "message":"error-secret"
    },"provider":"invalid label"});
    for mut failure in [
        json!({"error":{"message":"error-secret"}}),
        json!({"choices":[{"delta":echo,"finish_reason":"error"}]}),
        json!({"choices":[{"delta":echo,"finish_reason":"failed"}]}),
        json!({"choices":[{"delta":echo,"finish_reason":"network_error"}]}),
    ] {
        failure["usage"] = json!({"cost":0.12,"message":"error-secret"});
        for start in [Stream::default, Stream::openrouter] {
            let s = events(start(), &[head.clone(), failure.clone(), bill.clone()]);
            assert_eq!(
                s.usage(),
                Some(&json!({
                    "cost":0.12,"total_tokens":23,
                    "completion_tokens_details":{"reasoning_tokens":4},
                    "input_tokens_details":{"cached_tokens":0}
                }))
            );
            assert_eq!(s.provider(), None);
            assert!(s.fragments().is_empty());
            let r = s.finish(|_, _| true);
            assert_eq!(r.terminal(), Terminal::Provider);
            assert_eq!(r.text(), "Keep this.");
            assert!(r.calls().is_empty());
            assert!(!format!("{r:?}").contains("error-secret"));
        }
    }
    let row = json!({"choices":[{"message":echo,"finish_reason":"network_error"}]});
    let r = Stream::complete(row.to_string().as_bytes(), |_, _| true);
    assert_eq!(r.terminal(), Terminal::Provider);
    assert!(r.failed_dialogue().is_none());
}
