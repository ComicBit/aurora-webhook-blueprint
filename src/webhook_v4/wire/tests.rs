use super::*;
use serde_json::json;

const SESSION: &str = "30000000-0000-4000-8000-000000000001";
const EVENT: &str = "40000000-0000-4000-8000-000000000001";
fn event(revision: u32) -> String {
    format!("40000000-0000-4000-8000-{revision:012}")
}
fn parse(method: &str, path: &str, value: serde_json::Value) -> Result<Payload> {
    Payload::parse(
        &Operation::parse(method, path).unwrap(),
        &serde_json::to_vec(&value).unwrap(),
    )
}
fn initial() -> Snapshot {
    match Payload::parse(
        &Operation::parse("POST", "/v4/sessions").unwrap(),
        include_bytes!("../../../fixtures/webhook-v4/session.json"),
    )
    .unwrap()
    {
        Payload::Metadata(Mutation::Create(v)) => v,
        _ => panic!("expected initial"),
    }
}
fn mutation(payload: Payload) -> Mutation {
    match payload {
        Payload::Metadata(v) => v,
        _ => panic!("expected metadata"),
    }
}

#[test]
fn exact_decimal_seconds_do_not_alias_upper_offsets_or_lose_positive_spans() {
    for (wire, ms) in [
        ("0", 0),
        ("0.001", 1),
        ("0e-99", 0),
        ("12.345", 12345),
        ("12345e-3", 12345),
        ("9007199254740.991", MAX_MILLIS),
    ] {
        let seconds: Seconds = serde_json::from_str(wire).unwrap();
        assert_eq!(seconds.0, ms);
        assert_eq!(
            serde_json::from_slice::<Seconds>(&serde_json::to_vec(&seconds).unwrap()).unwrap(),
            seconds
        );
    }
    for raw in [
        "-0",
        "-0.1",
        "0.0001",
        "9007199254740.992",
        "9007199254740.9911",
        "1e1001",
        "null",
        "\"0.1\"",
        "true",
    ] {
        assert!(serde_json::from_str::<Seconds>(raw).is_err(), "{raw}");
    }
    let v = initial();
    let turns = v.transcript.as_ref().unwrap();
    assert!(turns[1].start < turns[0].end);
    assert_eq!(turns[2].end.0 - turns[2].start.0, 1);
    assert_eq!(turns[2].speaker, None);
    assert_eq!(turns[2].text, "  ");
    assert_eq!(turns[0].text, "Morning.\nCan we begin?");
    assert_eq!(turns[1].text, "Yes — let's go.");
    assert_eq!(v.recorded_at, None);
}

#[test]
fn initial_optional_content_is_never_required_or_fabricated() {
    let base = json!({"version":4,"event_id":EVENT,"session_id":SESSION,"revision":1,"duration_seconds":0});
    for extra in [
        json!({}),
        json!({"notes":{"summary":"Notes only","title":""}}),
        json!({"transcript":[],"speaker_count":0}),
        json!({"extensions":{"business.sales":{"completed":false}}}),
    ] {
        let mut v = base.clone();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let p = parse("POST", "/v4/sessions", v).unwrap();
        let next = mutation(p).apply(None, 0).unwrap().0;
        assert!(next.recorded_at.is_none());
    }
    for extra in [
        json!({"recorded_at":null}),
        json!({"recorded_at":"not-a-time"}),
        json!({"notes":null}),
        json!({"transcript":null}),
        json!({"speakers":null}),
        json!({"languages":null}),
        json!({"notes":{"summary":null}}),
        json!({"notes":{"action_items":null}}),
    ] {
        let mut v = base.clone();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(parse("POST", "/v4/sessions", v).is_err());
    }
    let empty_actions=mutation(parse("POST","/v4/sessions",json!({"version":4,"event_id":EVENT,"session_id":SESSION,"revision":1,"duration_seconds":0,"notes":{"action_items":[]}})).unwrap());
    assert!(empty_actions.required_features().action_items);
}

#[test]
fn strict_shapes_reject_internal_ids_duplicate_keys_positional_objects_and_bad_speakers() {
    let op = Operation::parse("POST", "/v4/sessions").unwrap();
    let raw = format!(
        "{{\"version\":4,\"event_id\":\"{EVENT}\",\"session_id\":\"{SESSION}\",\"revision\":1,\"duration_seconds\":1,\"duration_seconds\":2}}"
    );
    assert!(Payload::parse(&op, raw.as_bytes()).is_err());
    let mut value = serde_json::to_value(initial()).unwrap();
    value["transcript"][0]["id"] = json!(EVENT);
    assert!(parse("POST", "/v4/sessions", value.clone()).is_err());
    value["transcript"][0].as_object_mut().unwrap().remove("id");
    value["transcript"][0]
        .as_object_mut()
        .unwrap()
        .remove("speaker");
    assert!(parse("POST", "/v4/sessions", value.clone()).is_err());
    value["transcript"][0] = json!([0, 1, null, "positional"]);
    assert!(parse("POST", "/v4/sessions", value.clone()).is_err());
    let mut value = serde_json::to_value(initial()).unwrap();
    value["notes"] = json!(["title", "summary", []]);
    assert!(parse("POST", "/v4/sessions", value).is_err());
    let prefix = format!(
        "{{\"version\":4,\"event_id\":\"{EVENT}\",\"session_id\":\"{SESSION}\",\"revision\":1,\"duration_seconds\":1,"
    );
    for tail in [
        "\"speakers\":{\"1\":\"A\",\"1\":\"B\"}}",
        "\"speakers\":{\"01\":\"A\"}}",
        "\"speakers\":{\"1\":\"  \"}}",
        "\"transcript\":[{\"start\":0,\"end\":1,\"speaker\":0,\"text\":\"\"}]}",
    ] {
        assert!(Payload::parse(&op, format!("{prefix}{tail}").as_bytes()).is_err());
    }
}

#[test]
fn notes_sales_and_actions_have_explicit_clear_and_never_recycle_semantics() {
    let mut current = initial();
    let mut high = 0;
    for (rev, method, suffix, fields) in [
        (
            2,
            "PATCH",
            "notes",
            json!({"title":"Generated title","summary":"First summary"}),
        ),
        (3, "PATCH", "notes", json!({"summary":null})),
        (
            4,
            "POST",
            "notes/action-items",
            json!({"id":7,"text":"Original text","completed":false}),
        ),
        (
            5,
            "PATCH",
            "notes/action-items/7",
            json!({"completed":true}),
        ),
        (6, "DELETE", "notes/action-items/7", json!({})),
        (
            7,
            "PATCH",
            "extensions/business.sales",
            json!({"completed":true,"amount":"9223372036854775807","currency":"PLN"}),
        ),
        (
            8,
            "PATCH",
            "extensions/business.sales",
            json!({"completed":false,"amount":null,"currency":null}),
        ),
    ] {
        let mut body = fields;
        body["event_id"] = json!(event(rev));
        body["revision"] = json!(rev);
        (current, high) =
            mutation(parse(method, &format!("/v4/sessions/{SESSION}/{suffix}"), body).unwrap())
                .apply(Some(current), high)
                .unwrap();
    }
    assert_eq!(
        current.notes.as_ref().unwrap().title.as_deref(),
        Some("Generated title")
    );
    assert_eq!(current.notes.as_ref().unwrap().summary, None);
    assert!(
        current
            .notes
            .as_ref()
            .unwrap()
            .action_items
            .as_ref()
            .unwrap()
            .is_empty()
    );
    assert_eq!(high, 7);
    let sale = current.extensions.as_ref().unwrap().sales.as_ref().unwrap();
    assert!(!sale.completed);
    assert!(sale.amount.is_none() && sale.currency.is_none());
    let add = mutation(
        parse(
            "POST",
            &format!("/v4/sessions/{SESSION}/notes/action-items"),
            json!({"event_id":event(9),"revision":9,"id":7,"text":"recycled","completed":false}),
        )
        .unwrap(),
    );
    assert!(matches!(
        add.apply(Some(current.clone()), high),
        Err(Failure::Conflict)
    ));
    for fields in [
        json!({}),
        json!({"completed":null}),
        json!({"amount":null}),
        json!({"currency":null}),
    ] {
        let mut body = fields;
        body["event_id"] = json!(event(9));
        body["revision"] = json!(9);
        assert!(
            parse(
                "PATCH",
                &format!("/v4/sessions/{SESSION}/extensions/business.sales"),
                body
            )
            .is_err()
        );
    }
    let patch = mutation(
        parse(
            "PATCH",
            &format!("/v4/sessions/{SESSION}/notes"),
            json!({"event_id":event(9),"revision":9,"title":null}),
        )
        .unwrap(),
    );
    assert!(patch.required_features().title);
    assert!(!patch.required_features().summary);
}

#[test]
fn transcript_registry_replacement_validates_the_complete_result_atomically() {
    let original = initial();
    let op = format!("/v4/sessions/{SESSION}/transcript");
    for fields in [
        json!({"transcript":[{"start":0,"end":6.001,"speaker":null,"text":"outside"}]}),
        json!({"transcript":[{"start":1,"end":2,"speaker":null,"text":"a"},{"start":0,"end":1,"speaker":null,"text":"b"}]}),
        json!({"transcript":[],"speakers":{"1":"A","2":"B","3":"C"},"speaker_count":2}),
        json!({"transcript":[{"start":0,"end":0,"speaker":null,"text":"zero"}]}),
    ] {
        let mut fields = fields;
        fields["event_id"] = json!(event(2));
        fields["revision"] = json!(2);
        let patch = mutation(parse("PUT", &op, fields).unwrap());
        assert!(matches!(
            patch.apply(Some(original.clone()), 0),
            Err(Failure::Invalid)
        ));
    }
    let patch=mutation(parse("PUT",&op,json!({"event_id":event(2),"revision":2,"transcript":[],"speakers":{},"speaker_count":0,"languages":[]})).unwrap());
    let next = patch.apply(Some(original), 0).unwrap().0;
    assert!(next.transcript.unwrap().is_empty());
    assert!(next.speakers.unwrap().is_empty());
    assert_eq!(next.speaker_count, Some(0));
}

#[test]
fn canonical_paths_do_not_alias_operation_or_target() {
    for (method, path) in [
        ("POST", "/v4/sessions/"),
        ("POST", "/v4/sessions?x=1"),
        ("GET", "/v4/check"),
        ("DELETE", &format!("/v4/sessions/{SESSION}")),
        ("PATCH", &format!("/v4/sessions/{SESSION}/speakers/01")),
        ("PUT", &format!("/v4/sessions/{SESSION}/audio/chunks/01")),
        ("POST", "/v4//sessions"),
        ("POST", "/v4/../v4/sessions"),
        (
            "PUT",
            "/v4/sessions/30000000%2D0000-4000-8000-000000000001/transcript",
        ),
    ] {
        assert!(Operation::parse(method, path).is_none(), "{method} {path}");
    }
    assert_eq!(
        Operation::parse("PUT", &format!("/v4/sessions/{SESSION}/audio/chunks/0"))
            .unwrap()
            .kind,
        Kind::AudioChunk(0)
    );
}

#[test]
fn supplied_label_can_name_an_assigned_reference_and_unknown_sale_can_be_removed() {
    let mut current = initial();
    current.speakers = None;
    let named = mutation(
        parse(
            "PATCH",
            &format!("/v4/sessions/{SESSION}/speakers/1"),
            json!({"event_id":event(2),"revision":2,"name":"Supplied name"}),
        )
        .unwrap(),
    );
    let (current, high) = named.apply(Some(current), 0).unwrap();
    assert_eq!(current.speakers.as_ref().unwrap()["1"], "Supplied name");
    let missing = mutation(
        parse(
            "PATCH",
            &format!("/v4/sessions/{SESSION}/speakers/9"),
            json!({"event_id":event(3),"revision":3,"name":"Not a known speaker"}),
        )
        .unwrap(),
    );
    assert!(matches!(
        missing.apply(Some(current.clone()), high),
        Err(Failure::NotFound)
    ));
    let sale=mutation(parse("PATCH",&format!("/v4/sessions/{SESSION}/extensions/business.sales"),json!({"event_id":event(3),"revision":3,"completed":true,"amount":"123.45","currency":"PLN"})).unwrap());
    let (current, high) = sale.apply(Some(current), high).unwrap();
    let clear=mutation(parse("PATCH",&format!("/v4/sessions/{SESSION}/extensions/business.sales"),json!({"event_id":event(4),"revision":4,"completed":null,"amount":null,"currency":null})).unwrap());
    assert!(clear.required_features().sales);
    let cleared = clear.apply(Some(current), high).unwrap().0;
    assert!(cleared.extensions.is_none());
    for fields in [
        json!({"completed":null}),
        json!({"completed":null,"amount":null}),
        json!({"completed":null,"amount":"0","currency":"PLN"}),
    ] {
        let mut fields = fields;
        fields["event_id"] = json!(event(5));
        fields["revision"] = json!(5);
        assert!(
            parse(
                "PATCH",
                &format!("/v4/sessions/{SESSION}/extensions/business.sales"),
                fields
            )
            .is_err()
        );
    }
}

#[test]
fn published_example_requests_produce_the_documented_recording_state() {
    let create = Payload::parse(
        &Operation::parse("POST", "/v4/sessions").unwrap(),
        include_bytes!("../../../examples/webhook-v4/session.json"),
    )
    .unwrap();
    let (mut current, mut high) = mutation(create).apply(None, 0).unwrap();
    let cases: [(&str, &str, &[u8]); 8] = [
        (
            "PATCH",
            "notes",
            include_bytes!("../../../examples/webhook-v4/notes-update.json"),
        ),
        (
            "PATCH",
            "speakers/2",
            include_bytes!("../../../examples/webhook-v4/speaker-rename.json"),
        ),
        (
            "POST",
            "notes/action-items",
            include_bytes!("../../../examples/webhook-v4/action-add.json"),
        ),
        (
            "PATCH",
            "notes/action-items/1",
            include_bytes!("../../../examples/webhook-v4/action-toggle.json"),
        ),
        (
            "DELETE",
            "notes/action-items/1",
            include_bytes!("../../../examples/webhook-v4/action-remove.json"),
        ),
        (
            "PATCH",
            "extensions/business.sales",
            include_bytes!("../../../examples/webhook-v4/sales-update.json"),
        ),
        (
            "PATCH",
            "extensions/business.sales",
            include_bytes!("../../../examples/webhook-v4/sales-clear.json"),
        ),
        (
            "PUT",
            "transcript",
            include_bytes!("../../../examples/webhook-v4/transcript-replacement.json"),
        ),
    ];
    for (method, suffix, raw) in cases {
        let payload = Payload::parse(
            &Operation::parse(method, &format!("/v4/sessions/{SESSION}/{suffix}")).unwrap(),
            raw,
        )
        .unwrap();
        (current, high) = mutation(payload).apply(Some(current), high).unwrap();
        if current.revision == 5 {
            assert!(
                current
                    .notes
                    .as_ref()
                    .unwrap()
                    .action_items
                    .as_ref()
                    .unwrap()[0]
                    .completed
            );
        }
        if current.revision == 7 {
            let sale = current.extensions.as_ref().unwrap().sales.as_ref().unwrap();
            assert_eq!(sale.amount.as_deref(), Some("123.45"));
            assert_eq!(sale.currency.as_deref(), Some("PLN"));
        }
        if current.revision == 8 {
            assert!(current.extensions.is_none());
        }
    }
    assert_eq!(current.revision, 9);
    assert_eq!(high, 1);
    assert_eq!(current.speakers.as_ref().unwrap()["2"], "Sam");
    assert_eq!(
        current.transcript.as_ref().unwrap()[0].text,
        "Morning.\nLet's begin."
    );
    assert!(
        current
            .notes
            .as_ref()
            .unwrap()
            .action_items
            .as_ref()
            .unwrap()
            .is_empty()
    );
}
