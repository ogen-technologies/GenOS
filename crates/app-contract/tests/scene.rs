use gen_app_contract::{scene::*, *};
#[test]
fn declared_widget_fields_require_the_sharing_resource() {
    let mut manifest = AppManifest {
        target: None,
        bundle: Text::literal("org.test.app"),
        name: Text::literal("Test"),
        description: Text::EMPTY,
        version: 1,
        abi: 4,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0,
        fields: [None; FIELD_CAPACITY],
        #[cfg(feature = "metadata")]
        integration: None,
    };
    manifest.fields[0] = Some(FieldDeclaration {
        key: Text::literal("count"),
        label: Text::literal("Compteur"),
        kind: ValueKind::Integer,
        ttl_seconds: 30,
    });
    assert_eq!(manifest.validate(), Err(AppError::Invalid));
    manifest.permissions = manifest.permissions.with(Resource::DataShare);
    assert_eq!(manifest.validate(), Ok(()));
}
#[test]
fn roundtrip_rejects_overflow_and_never_reaches_trusted_chrome() {
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Button,
        x: 200,
        y: 300,
        width: 80,
        height: 80,
        text: Text::literal("+"),
        value: 0,
    });
    let mut wire = [0; SCENE_BYTES];
    let len = scene.encode(&mut wire).unwrap();
    assert_eq!(
        &wire[..7],
        b"OGSC\x01\0\x01",
        "legacy scenes keep their original encoding"
    );
    assert_eq!(AppScene::decode(&wire[..len]).unwrap(), scene);
    for cut in 0..len {
        assert!(AppScene::decode(&wire[..cut]).is_err());
    }
    scene.nodes[0].as_mut().unwrap().x = u16::MAX;
    assert!(scene.validate().is_err());
    for event in [
        AppEvent::Start,
        AppEvent::Activate(5),
        AppEvent::TextChanged(3, Text::literal("écriture")),
        AppEvent::ServiceReady(7),
    ] {
        let mut wire = [0; EVENT_BYTES];
        let len = event.encode(&mut wire).unwrap();
        assert_eq!(AppEvent::decode(&wire[..len]).unwrap(), event);
    }
}
