use gen_app_contract::{actions::*, icons::*, scene::*, *};
#[test]
fn svg_is_inert_bounded_and_keeps_theme_variants_distinct() {
    let svg = r##"<svg viewBox="0 0 24 24" fill="none" stroke="#A8EAD6"><path d="M 2 12 C 2 2 22 2 22 12 Q 12 22 2 12 Z"/></svg>"##;
    let icon = SvgIcon::parse(svg).unwrap();
    assert_eq!(icon.segments().len(), 17);
    assert!(
        icon.segments()
            .iter()
            .all(|s| (0..=6144).contains(&s.from.0) && (0..=6144).contains(&s.to.1))
    );
    let light = SvgIcon::parse(&svg.replace("#A8EAD6", "#185E4D")).unwrap();
    let variants = IconVariants { dark: icon, light };
    assert_ne!(variants.for_dark(true), variants.for_dark(false));
    for bad in [
        svg.replace("<path ", "<script "),
        svg.replace("fill=\"none\"", "onload=\"run()\""),
        svg.replace("M 2", "M -2"),
        svg.replace("M 2", "M 25"),
        svg.replace("#A8EAD6", "url(x)"),
        svg.replace("C 2", "c 2"),
        svg.replace("</svg>", "<use href=\"https://example.org/x\"/></svg>"),
        svg.replace("Q 12", "Q &x;"),
    ] {
        assert!(SvgIcon::parse(&bad).is_err(), "accepted {bad}");
    }
    assert!(SvgIcon::parse(&" ".repeat(SOURCE_BYTES + 1)).is_err());
    let many = format!(
        "<svg viewBox=\"0 0 24 24\"><path d=\"M 0 0 {}\"/></svg>",
        "L 1 1 ".repeat(97)
    );
    assert!(SvgIcon::parse(&many).is_err());
}
#[test]
fn typed_action_wire_is_strict_and_back_is_opt_in_per_scene() {
    assert!(core::mem::size_of::<Invocation>() <= 104);
    assert!(core::mem::size_of::<AppEvent>() <= 120);
    assert_eq!(EVENT_BYTES, 104, "preserve native event buffer budget");
    let long = Some(Value::Text(Text::new(&"a".repeat(64)).unwrap()));
    assert_eq!(
        Invocation::new(1, [long, long, long]),
        Err(AppError::Capacity)
    );
    let event = AppEvent::Invoke(
        Invocation::new(
            9,
            [
                Some(Value::Text(Text::literal("Une note"))),
                Some(Value::Integer(-42)),
                Some(Value::Boolean(true)),
            ],
        )
        .unwrap(),
    );
    assert!(
        !format!("{event:?}").contains("Une note"),
        "diagnostics must not log action arguments"
    );
    let mut wire = [0; EVENT_BYTES];
    let n = event.encode(&mut wire).unwrap();
    assert_eq!(AppEvent::decode(&wire[..n]).unwrap(), event);
    for size in 0..n {
        assert!(AppEvent::decode(&wire[..size]).is_err());
    }
    wire[n - 1] = 2;
    assert!(AppEvent::decode(&wire[..n]).is_err());
    let mut scene = AppScene::default();
    let mut bytes = [0; SCENE_BYTES];
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(bytes[4], 1);
    assert_eq!(AppScene::decode(&bytes[..n]).unwrap(), scene);
    scene.chrome.can_go_back = true;
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(bytes[4], 4);
    assert_eq!(AppScene::decode(&bytes[..n]).unwrap(), scene);
    bytes[4] = 3;
    assert!(AppScene::decode(&bytes[..n]).is_err());
}

#[test]
fn abi3_messages_reject_truncation_trailing_bytes_and_keep_private_values_out_of_logs() {
    let d = Descriptor {
        target: AppId::Notes,
        application: Text::literal("Notes"),
        action: 7,
        key: Text::literal("create"),
        title: Text::literal("Créer"),
        parameters: [
            Some(Parameter {
                key: Text::literal("value"),
                kind: ValueKind::Text,
                required: true,
            }),
            None,
            None,
        ],
        permissions: Permissions::NONE.with(Resource::DataShare),
        account_required: false,
        assistant_allowed: true,
        result: Some(ValueKind::Integer),
    };
    let mut bytes = [0; DESCRIPTOR_BYTES];
    let n = d.encode(&mut bytes).unwrap();
    assert_eq!(Descriptor::decode(&bytes[..n]).unwrap(), d);
    for cut in 0..n {
        assert!(Descriptor::decode(&bytes[..cut]).is_err());
    }
    assert!(Descriptor::decode(&bytes[..n + 1]).is_err());
    let r = Request {
        target: AppId::Notes,
        invocation: Invocation::new(7, [Some(Value::Text(Text::literal("secret"))), None, None])
            .unwrap(),
    };
    let mut bytes = [0; REQUEST_BYTES];
    let n = r.encode(&mut bytes).unwrap();
    assert_eq!(Request::decode(&bytes[..n]).unwrap(), r);
    for cut in 0..n {
        assert!(Request::decode(&bytes[..cut]).is_err());
    }
    assert!(Request::decode(&bytes[..n + 1]).is_err());
    let result = Completion {
        request: u32::MAX,
        result: Ok(Some(Value::Text(Text::literal("private result")))),
    };
    assert!(!format!("{result:?}").contains("private result"));
    let event = AppEvent::ActionResult(result);
    let mut bytes = [0; EVENT_BYTES];
    let n = event.encode(&mut bytes).unwrap();
    assert_eq!(AppEvent::decode(&bytes[..n]).unwrap(), event);
    for cut in 0..n {
        assert!(AppEvent::decode(&bytes[..cut]).is_err());
    }
    assert!(AppEvent::decode(&bytes[..n + 1]).is_err());
    // Responsive presentation extends the host ABI; older scene encodings
    // remain admitted, while a future ABI must never be inferred compatible.
    assert!((2..=6).all(supported_abi));
    assert!(!supported_abi(1) && !supported_abi(7));
}
#[test]
fn scene_routes_are_versioned_and_parent_chrome_cannot_disagree() {
    let mut scene = AppScene {
        navigation: Navigation {
            route: 2,
            parent: 1,
            change: NavigationChange::Push,
        },
        ..Default::default()
    };
    assert!(scene.validate().is_err());
    scene.chrome.can_go_back = true;
    let mut bytes = [0; SCENE_BYTES];
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(bytes[4], 5);
    assert_eq!(AppScene::decode(&bytes[..n]).unwrap(), scene);
    for cut in 0..n {
        assert!(AppScene::decode(&bytes[..cut]).is_err());
    }
    scene.navigation.parent = 2;
    assert!(scene.validate().is_err());
    scene.clear();
    assert_eq!(scene.navigation, Navigation::default());
}
