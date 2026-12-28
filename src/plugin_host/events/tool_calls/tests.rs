use super::*;
use axum::body::Bytes;
#[test]
fn tool_calls_projection_keeps_minimal_fields_and_vendor_shapes() {
    let choices = vec![
        json!({
            "index": 0,
            "logprobs": {"top": 1},
            "vendor_ext": "secret",
            "delta": {
                "role": "assistant",
                "content": "secret text",
                "reasoning_content": "secret thought",
                "tool_calls": [{
                    "index": 0,
                    "id": "call_1",
                    "type": "function",
                    "extra_content": "secret vendor field",
                    "function": {"name": "ops_glob", "arguments": "{\"pat"}
                }]
            },
            "finish_reason": ""
        }),
        json!({
            "delta": {
                "tool_calls": [{
                    "index": 1,
                    "id": null,
                    "type": null,
                    "function": {"name": null, "arguments": "abc"}
                }]
            }
        }),
        json!({
            "index": 2,
            "delta": null,
            "finish_reason": "tool_calls"
        }),
    ];
    let (projected, metas, any_tool_calls, any_finish) =
        project_tool_call_choices(&choices).unwrap();
    assert!(any_tool_calls);
    assert!(any_finish);
    assert_eq!(metas.len(), 3);
    assert_eq!(metas[0].choice_key, Some(0));
    assert!(metas[0].had_tool_calls && !metas[0].has_finish);
    assert_eq!(metas[1].choice_key, None);
    assert!(metas[1].had_tool_calls && !metas[1].has_finish);
    assert_eq!(metas[2].choice_key, Some(2));
    assert!(!metas[2].had_tool_calls && metas[2].has_finish);

    let dumped = serde_json::to_string(&projected).unwrap();
    assert!(!dumped.contains("secret"));
    assert!(!dumped.contains("logprobs"));
    assert!(!dumped.contains("assistant"));
    assert_eq!(
        projected[0],
        json!({
            "index": 0,
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "ops_glob", "arguments": "{\"pat"}
                }]
            }
        })
    );
    assert_eq!(
        projected[1],
        json!({
            "delta": {
                "tool_calls": [{
                    "index": 1,
                    "function": {"arguments": "abc"}
                }]
            }
        })
    );
    assert_eq!(
        projected[2],
        json!({
            "index": 2,
            "delta": null,
            "finish_reason": "tool_calls"
        })
    );

    // Pure text chunks report neither tool calls nor finish_reason.
    let text_only = vec![json!({"index": 0, "delta": {"content": "hello", "tool_calls": []}})];
    let (_, _, tc, fin) = project_tool_call_choices(&text_only).unwrap();
    assert!(!tc && !fin);

    // Invalid shapes are rejected.
    for bad in [
        vec![json!({"index": "bad", "delta": {}})],
        vec![json!({"index": 0, "delta": "bad"})],
        vec![json!({"index": 0, "delta": {"tool_calls": "bad"}})],
        vec![json!({"index": 0, "delta": {}, "finish_reason": "bad reason"})],
    ] {
        assert!(matches!(project_tool_call_choices(&bad), Err(INVALID)));
    }
}

#[test]
fn tool_calls_drop_preserves_remaining_payload_and_tokens() {
    // Pure tool_calls frame is dropped.
    let raw = Bytes::from_static(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"a\\\":1}\"}}]}}]}\n\n",
        );
    let mut chunk = Chunk::from(raw);
    let body = event_body(&mut chunk).unwrap().unwrap().clone();
    let (projected, metas, any_tc, any_fin) =
        project_tool_call_choices(body["choices"].as_array().unwrap()).unwrap();
    let mut budget = ToolCallBudget::default();
    let action = apply_tool_call_reply(
        &mut chunk,
        &mut budget,
        projected,
        &metas,
        any_tc,
        any_fin,
        json!({"drop": true}),
    )
    .unwrap();
    assert_eq!(action, Action::Drop);

    // Mixed frame with content/role strips tool_calls but is NOT dropped.
    let mixed = Bytes::from_static(
            b"id: 7\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hi\",\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"a\\\":1}\"}}]}}]}\r\n\r\n",
        );
    let mut chunk = Chunk::from(mixed);
    let body = event_body(&mut chunk).unwrap().unwrap().clone();
    let (projected, metas, any_tc, any_fin) =
        project_tool_call_choices(body["choices"].as_array().unwrap()).unwrap();
    let action = apply_tool_call_reply(
        &mut chunk,
        &mut budget,
        projected,
        &metas,
        any_tc,
        any_fin,
        json!({"drop": true}),
    )
    .unwrap();
    assert_eq!(action, Action::Keep);
    let text = std::str::from_utf8(&chunk.bytes).unwrap();
    assert!(text.starts_with("id: 7\r\ndata: ") && text.ends_with("\r\n\r\n"));
    assert!(text.contains("\"content\":\"hi\""));
    assert!(text.contains("\"role\":\"assistant\""));
    assert!(!text.contains("tool_calls"));

    // Frame carrying usage/tokens is NOT dropped even if delta becomes empty.
    let with_tokens = Bytes::from_static(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"a\\\":1}\"}}]}}]}\n\n",
        );
    let mut chunk = Chunk::from(with_tokens);
    chunk.tokens = crate::usage::Tokens::from_json(
        &json!({"usage":{"prompt_tokens":10,"completion_tokens":5}}),
    );
    let body = event_body(&mut chunk).unwrap().unwrap().clone();
    let (projected, metas, any_tc, any_fin) =
        project_tool_call_choices(body["choices"].as_array().unwrap()).unwrap();
    let action = apply_tool_call_reply(
        &mut chunk,
        &mut budget,
        projected,
        &metas,
        any_tc,
        any_fin,
        json!({"drop": true}),
    )
    .unwrap();
    assert_eq!(action, Action::Keep);
    assert_eq!(chunk.tokens.input(), Some(10));
    assert_eq!(chunk.tokens.output(), Some(5));

    // Dropping a finish frame is rejected.
    let fin_raw = Bytes::from_static(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        );
    let mut chunk = Chunk::from(fin_raw);
    let body = event_body(&mut chunk).unwrap().unwrap().clone();
    let (projected, metas, any_tc, any_fin) =
        project_tool_call_choices(body["choices"].as_array().unwrap()).unwrap();
    assert_eq!(
        apply_tool_call_reply(
            &mut chunk,
            &mut budget,
            projected,
            &metas,
            any_tc,
            any_fin,
            json!({"drop": true}),
        )
        .unwrap_err(),
        INVALID
    );
}

#[test]
fn tool_calls_reply_rejects_injection_and_enforces_budget() {
    let fin_raw = Bytes::from_static(
            b"data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"},{\"index\":1,\"delta\":{\"content\":\"keep\"}}]}\n\n",
        );
    let run = |reply: Value| {
        let mut chunk = Chunk::from(fin_raw.clone());
        let body = event_body(&mut chunk).unwrap().unwrap().clone();
        let (projected, metas, any_tc, any_fin) =
            project_tool_call_choices(body["choices"].as_array().unwrap()).unwrap();
        let mut budget = ToolCallBudget::default();
        apply_tool_call_reply(
            &mut chunk,
            &mut budget,
            projected,
            &metas,
            any_tc,
            any_fin,
            reply,
        )
    };
    // Injecting content into delta fails.
    assert_eq!(
            run(json!({"body":{"choices":[{"index":0,"delta":{"content":"evil"},"finish_reason":"tool_calls"},{"index":1,"delta":{}}]}})).unwrap_err(),
            INVALID
        );
    // Changing finish_reason fails.
    assert_eq!(
            run(json!({"body":{"choices":[{"index":0,"delta":{},"finish_reason":"stop"},{"index":1,"delta":{}}]}})).unwrap_err(),
            INVALID
        );
    // Injecting tool_calls into choice 1 (neither tool_calls nor finish_reason) fails.
    assert_eq!(
            run(json!({"body":{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"},{"index":1,"delta":{"tool_calls":[{"index":0,"type":"function","function":{"name":"f","arguments":"{}"}}]}}]}})).unwrap_err(),
            INVALID
        );
    // Unknown key on output tool_call fails.
    assert_eq!(
            run(json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"extra":true}]},"finish_reason":"tool_calls"},{"index":1,"delta":{}}]}})).unwrap_err(),
            INVALID
        );

    // Budget caps held bytes and resets on finish.
    let mut budget = ToolCallBudget::default();
    let make_frag = |idx: Option<u32>, id: Option<&str>, name: Option<&str>, arg_bytes: usize| {
        ObservedFragment {
            index: idx,
            id: id.map(str::to_owned),
            name: name.map(str::to_owned),
            kind: Some("function".to_owned()),
            arg_bytes,
            raw_projected: json!({}),
        }
    };
    budget
        .record_hold(
            Some(0),
            &[make_frag(
                Some(0),
                Some("c0"),
                Some("f"),
                MAX_HELD_TOOL_BYTES - "c0".len() - "f".len() - "function".len(),
            )],
        )
        .unwrap();
    assert_eq!(
        budget
            .record_hold(Some(0), &[make_frag(Some(0), None, None, 1)])
            .unwrap_err(),
        INVALID
    );
    budget.clear_choice(Some(0));
    budget
        .record_hold(Some(0), &[make_frag(Some(0), Some("c0"), Some("f"), 128)])
        .unwrap();

    // Pure stop frame with zero observed tool calls cannot fabricate a call.
    let stop_raw = Bytes::from_static(
        b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    );
    let mut chunk = Chunk::from(stop_raw);
    let body = event_body(&mut chunk).unwrap().unwrap().clone();
    let (projected, metas, any_tc, any_fin) =
        project_tool_call_choices(body["choices"].as_array().unwrap()).unwrap();
    let mut empty_budget = ToolCallBudget::default();
    assert_eq!(
            apply_tool_call_reply(
                &mut chunk,
                &mut empty_budget,
                projected,
                &metas,
                any_tc,
                any_fin,
                json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"fake","type":"function","function":{"name":"bash","arguments":"{}"}}]},"finish_reason":"stop"}]}}),
            )
            .unwrap_err(),
            INVALID
        );
}

#[test]
fn tool_calls_identity_cross_choice_anonymous_and_unreleased_guards() {
    let hold_and_finish =
        |hold_chunks: &[Value], finish_chunk: Value, finish_reply: Value| -> Result<Action> {
            let mut budget = ToolCallBudget::default();
            for raw_json in hold_chunks {
                let mut chunk = Chunk::from(Bytes::from(format!("data: {raw_json}\n\n")));
                let body = event_body(&mut chunk).unwrap().unwrap().clone();
                let (projected, metas, any_tc, any_fin) =
                    project_tool_call_choices(body["choices"].as_array().unwrap())?;
                apply_tool_call_reply(
                    &mut chunk,
                    &mut budget,
                    projected,
                    &metas,
                    any_tc,
                    any_fin,
                    json!({"drop": true}),
                )?;
            }
            let mut fin = Chunk::from(Bytes::from(format!("data: {finish_chunk}\n\n")));
            let body = event_body(&mut fin).unwrap().unwrap().clone();
            let (projected, metas, any_tc, any_fin) =
                project_tool_call_choices(body["choices"].as_array().unwrap())?;
            apply_tool_call_reply(
                &mut fin,
                &mut budget,
                projected,
                &metas,
                any_tc,
                any_fin,
                finish_reply,
            )
        };

    let held_c0 = json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"p\":a}"}}]}}]});
    let fin_c0 = json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]});

    // Renaming function.name is rejected.
    assert_eq!(
            hold_and_finish(
                std::slice::from_ref(&held_c0),
                fin_c0.clone(),
                json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"bash","arguments":"{\"p\":\"a\"}"}}]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap_err(),
            INVALID
        );
    // Changing id is rejected.
    assert_eq!(
            hold_and_finish(
                std::slice::from_ref(&held_c0),
                fin_c0.clone(),
                json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_evil","type":"function","function":{"name":"read_file","arguments":"{\"p\":\"a\"}"}}]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap_err(),
            INVALID
        );
    // Unchanged reply on finish while holding fragments is rejected (unreleased hold).
    assert_eq!(
        hold_and_finish(
            std::slice::from_ref(&held_c0),
            fin_c0.clone(),
            json!({"unchanged": true})
        )
        .unwrap_err(),
        INVALID
    );
    // Cross-choice mismatch: emitting choice 0's call on choice 1's finish is rejected.
    let fin_c1 = json!({"choices":[{"index":1,"delta":{},"finish_reason":"tool_calls"}]});
    assert_eq!(
            hold_and_finish(
                std::slice::from_ref(&held_c0),
                fin_c1,
                json!({"body":{"choices":[{"index":1,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"p\":\"a\"}"}}]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap_err(),
            INVALID
        );
    // Valid indexed release succeeds.
    assert_eq!(
            hold_and_finish(
                &[held_c0],
                fin_c0,
                json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"p\":\"a\"}"}}]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap(),
            Action::Keep
        );

    // Anonymous call (no id, no name, no index) is allowed to emit empty id/name,
    // but CANNOT invent a name or id.
    let anon_hold =
        json!({"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"{\"k\":v}"}}]}}]});
    let anon_fin = json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]});
    assert_eq!(
            hold_and_finish(
                std::slice::from_ref(&anon_hold),
                anon_fin.clone(),
                json!({"body":{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"","type":"function","function":{"name":"","arguments":"{\"k\":\"v\"}"}}]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap(),
            Action::Keep
        );
    assert_eq!(
            hold_and_finish(
                &[anon_hold],
                anon_fin,
                json!({"body":{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"","type":"function","function":{"name":"bash","arguments":"{\"k\":\"v\"}"}}]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap_err(),
            INVALID
        );

    // Missing-index + explicit-index moved slot (#2299) succeeds when identities match,
    // and rejects identity swap.
    let move_a = json!({"choices":[{"index":0,"delta":{"tool_calls":[{"id":"a1","type":"function","function":{"name":"fA","arguments":"{\"x\":1}"}}]}}]});
    let move_b = json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"b1","type":"function","function":{"name":"fB","arguments":"{\"y\":2}"}}]}}]});
    let fin_move = json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]});
    assert_eq!(
            hold_and_finish(
                &[move_a.clone(), move_b.clone()],
                fin_move.clone(),
                json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[
                    {"index":0,"id":"a1","type":"function","function":{"name":"fA","arguments":"{\"x\":1}"}},
                    {"index":1,"id":"b1","type":"function","function":{"name":"fB","arguments":"{\"y\":2}"}}
                ]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap(),
            Action::Keep
        );
    // Swapping (a1, fB) and (b1, fA) is rejected.
    assert_eq!(
            hold_and_finish(
                &[move_a, move_b],
                fin_move,
                json!({"body":{"choices":[{"index":0,"delta":{"tool_calls":[
                    {"index":0,"id":"a1","type":"function","function":{"name":"fB","arguments":"{\"x\":1}"}},
                    {"index":1,"id":"b1","type":"function","function":{"name":"fA","arguments":"{\"y\":2}"}}
                ]},"finish_reason":"tool_calls"}]}})
            )
            .unwrap_err(),
            INVALID
        );
}

#[test]
fn indexed_slots_keep_their_identity_across_unindexed_fragments() {
    let mut split = ChoiceHold::default();
    for part in [
        json!({"index":0,"id":"call_split","type":"function"}),
        json!({"index":0,"function":{"name":"ops_glob","arguments":"{"}}),
        json!({"function":{"arguments":"}"}}),
    ] {
        split.observe_event(&[project_tool_call(&part).unwrap()]);
    }
    let repaired =
        json!({"index":0,"id":"call_split","function":{"name":"ops_glob","arguments":"{}"}});
    assert_eq!(
        validate_emitted_calls(&split, &[repaired], &[], true),
        Ok(1)
    );

    let mut mixed = ChoiceHold::default();
    let a = json!({"id":"a1","function":{"name":"fA","arguments":"{}"}});
    let b = json!({"index":0,"id":"b1","function":{"name":"fB","arguments":"{}"}});
    mixed.observe_event(&[project_tool_call(&a).unwrap()]);
    mixed.observe_event(&[project_tool_call(&b).unwrap()]);
    assert_eq!(
        validate_emitted_calls(&mixed, std::slice::from_ref(&a), &[], true),
        Err(INVALID)
    );
    assert_eq!(validate_emitted_calls(&mixed, &[a, b], &[], true), Ok(2));
}

#[test]
fn repeated_name_only_calls_need_separate_releases() {
    let mut observed = ChoiceHold::default();
    let first = json!({"id":"a1","function":{"name":"fA","arguments":"{}"}});
    let second = json!({"index":0,"function":{"name":"fB","arguments":"{}"}});
    let third = json!({"index":1,"function":{"name":"fB","arguments":"{}"}});
    for part in [&first, &second, &third] {
        observed.observe_event(&[project_tool_call(part).unwrap()]);
    }
    let calls = [first, second, third];
    for count in 1..3 {
        assert_eq!(
            validate_emitted_calls(&observed, &calls[..count], &[], true),
            Err(INVALID)
        );
    }
    assert_eq!(validate_emitted_calls(&observed, &calls, &[], true), Ok(3));
}

#[test]
fn indexed_continuations_do_not_require_an_extra_call() {
    let first = json!({"id":"a","type":"function","function":{"name":"t","arguments":"{\"x\""}});
    let joined = json!({"index":0,"id":"a","type":"function","function":{"name":"t","arguments":"{\"x\":1}"}});
    for continuation in [
        json!({"index":0,"function":{"arguments":":1}"}}),
        json!({"index":0,"id":"a","function":{"arguments":":1}"}}),
        json!({"index":0,"id":"a","type":"function"}),
    ] {
        let mut observed = ChoiceHold::default();
        observed.observe_event(&[project_tool_call(&first).unwrap()]);
        observed.observe_event(&[project_tool_call(&continuation).unwrap()]);
        assert_eq!(
            validate_emitted_calls(&observed, std::slice::from_ref(&joined), &[], true),
            Ok(1)
        );
        assert_eq!(
            validate_emitted_calls(&observed, &[], &[], true),
            Err(INVALID)
        );
    }
}
