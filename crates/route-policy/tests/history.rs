use xingmang_route_policy::{
    ChangeReason, Conclusions, Health,
    Line::{Direct, Primary},
    MediaType, PROBE_BODY_LIMIT,
    Preference::Auto,
    ProbeTransport,
    Realm::{Legacy, Xingmang},
    Routes,
};

#[test]
fn legacy_direct_requires_evidence_of_a_fallback_but_xingmang_does_not() {
    for (reason, accepted) in [
        ("health-failed", true),
        ("line-down", true),
        ("payload-too-large", true),
        ("startup", false),
        ("recovered", false),
        ("unknown", false),
    ] {
        let raw = serde_json::json!({
            "version": 1, "lines": {"solov":"direct", "solov-api":"direct"},
            "changes": {"solov-api":{"from":"primary","to":"direct","reason":reason,"trigger":"manual","at":45}},
            "holds": {"solov-api":50}
        });
        let cache = Conclusions::decode(&serde_json::to_vec(&raw).unwrap());
        assert_eq!(cache.line(Xingmang), Some(Direct));
        assert_eq!(cache.line(Legacy), accepted.then_some(Direct));
        assert_eq!(cache.last_change(Legacy).is_some(), accepted);
        assert_eq!(Conclusions::decode(&cache.encode()), cache);
        let routes = Routes::new(Auto, Auto, cache);
        assert_eq!(routes.route(Legacy).settled, accepted);
        assert_eq!(
            routes.route(Legacy).line,
            if accepted { Direct } else { Primary }
        );
    }
}

#[test]
fn version_one_lines_without_metadata_are_supported_and_extra_keys_are_not_copied() {
    let cache = Conclusions::decode(br#"{"version":1,"lines":{"solov":"primary","solov-api":"primary","extra":"direct"},"unused":1}"#);
    assert_eq!(cache.line(Xingmang), Some(Primary));
    assert_eq!(cache.line(Legacy), Some(Primary));
    assert_eq!(cache.last_change(Xingmang), None);
    let encoded: serde_json::Value = serde_json::from_slice(&cache.encode()).unwrap();
    assert_eq!(
        encoded,
        serde_json::json!({"version":1,"lines":{"solov":"primary","solov-api":"primary"}})
    );
}

#[test]
fn malformed_data_does_not_promote_unknown_sites_or_fields_to_conclusions() {
    for raw in [
        "",
        "{",
        "null",
        "[]",
        r#"{"version":1,"lines":[]}"#,
        r#"{"version":2,"lines":{"solov":"primary"}}"#,
        r#"{"version":1,"lines":{"solov":"direct-hk","solov-api":1,"other":"primary"}}"#,
        r#"{"version":1,"lines":{"solov-api":"direct"}}"#,
    ] {
        assert_eq!(
            Conclusions::decode(raw.as_bytes()),
            Conclusions::default(),
            "{raw}"
        );
    }
    let mut oversized = br#"{"version":1,"lines":{"solov":"primary"}}"#.to_vec();
    oversized.resize(4097, b' ');
    assert_eq!(Conclusions::decode(&oversized), Conclusions::default());
    let cache = Conclusions::decode(br#"{
        "version":1, "lines":{"solov":"primary","solov-api":"primary"},
        "changes":{
            "solov":{"from":"direct","to":"primary","reason":"line-down","trigger":"not a code","at":100},
            "solov-api":{"from":"primary","to":"primary","reason":"startup","at":9007199254740992}
        }, "holds":{"solov":-1,"solov-api":1.1}
    }"#);
    assert_eq!(
        cache.last_change(Xingmang).unwrap().reason,
        ChangeReason::LineDown
    );
    assert_eq!(cache.last_change(Xingmang).unwrap().trigger, None);
    assert_eq!(cache.last_change(Legacy), None);
    let encoded = String::from_utf8(cache.encode()).unwrap();
    assert!(!encoded.contains("not a code"));
    assert!(!encoded.contains("holds"));
}

#[test]
fn single_writer_never_overwrites_newer_decisions_or_loses_them_on_failure() {
    let mut routes = Routes::default();
    routes.watch(Legacy, 100);
    let first_probe = routes.poll(100)[0];
    assert!(routes.observe(first_probe, Health::Up, 101));
    let first = routes.take_save().unwrap();
    assert_eq!(first.snapshot.line(Xingmang), None);
    routes.watch(Xingmang, 102);
    let direct = routes.poll(102)[0];
    assert_eq!(direct.line(), Direct);
    assert!(routes.observe(direct, Health::Up, 103));
    assert!(routes.take_save().is_none());
    routes.finish_save(first, true);
    let combined = routes.take_save().unwrap();
    assert_eq!(combined.snapshot.line(Xingmang), Some(Direct));
    assert_eq!(combined.snapshot.line(Legacy), Some(Primary));
    let expected = combined.snapshot.clone();
    routes.finish_save(combined, false);
    assert_eq!(routes.route(Xingmang).line, Direct);
    let retried = routes.take_save().unwrap();
    assert_eq!(retried.snapshot, expected);
    routes.finish_save(retried, true);
    assert!(routes.take_save().is_none());
}

#[test]
fn health_requires_anonymous_https_and_a_bounded_json_object_or_array() {
    let valid = ProbeTransport::ANONYMOUS_HTTPS;
    let json = MediaType::classify(" Application/problem+JSON; charset=utf-8");
    assert_eq!(json, MediaType::Json);
    assert_eq!(
        MediaType::classify("text/html; charset=UTF-8"),
        MediaType::Html
    );
    assert_eq!(
        MediaType::classify("application/xhtml+xml"),
        MediaType::Html
    );
    assert_eq!(MediaType::classify("application/jsonp"), MediaType::Other);
    for bad in [
        ProbeTransport {
            https: false,
            ..valid
        },
        ProbeTransport {
            sends_credentials: true,
            ..valid
        },
        ProbeTransport {
            follows_redirects: true,
            ..valid
        },
    ] {
        assert!(!bad.allowed());
        assert_eq!(bad.evaluate(200, false, json, b"{}"), Health::Down);
    }
    for body in ["{}", "[]", r#"{"valid":true}"#] {
        assert_eq!(
            valid.evaluate(200, false, json, body.as_bytes()),
            Health::Up
        );
    }
    for body in ["null", "true", "1", r#""str""#, "", "{", "<html>"] {
        assert_eq!(
            valid.evaluate(200, false, json, body.as_bytes()),
            Health::Down
        );
    }
    for status in [204, 302, 401, 500] {
        assert_eq!(valid.evaluate(status, false, json, b"{}"), Health::Down);
    }
    assert_eq!(valid.evaluate(200, true, json, b"{}"), Health::Down);
    assert_eq!(
        valid.evaluate(200, false, MediaType::Html, b"{}"),
        Health::Down
    );
    let mut large = b"[]".to_vec();
    large.resize(PROBE_BODY_LIMIT, b' ');
    assert_eq!(valid.evaluate(200, false, json, &large), Health::Up);
    large.push(b' ');
    assert_eq!(valid.evaluate(200, false, json, &large), Health::Down);
}
