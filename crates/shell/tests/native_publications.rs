use gen_app_contract::*;
use gen_desktop::data::{DataError, Field, Kind, Value};
use gen_shell::Shell;
#[test]
fn native_publications_require_both_consents_and_bind_type_version_and_ttl() {
    let mut shell = Shell::new();
    let id = AppId([7; 32]);
    let manager = shell.trusted_applications_mut();
    manager.trusted_policy_mut().set_locked(false, 0).unwrap();
    let manifest = AppManifest {
        target: None,
        bundle: Text::literal("org.test.publisher"),
        name: Text::literal("Test"),
        description: Text::EMPTY,
        version: 1,
        integration: None,
        abi: 4,
        permissions: Permissions::NONE.with(Resource::DataShare),
        data_schema: 1,
        icon_color: 0,
        fields: [
            Some(FieldDeclaration {
                key: Text::literal("count"),
                label: Text::literal("Compte"),
                kind: ValueKind::Integer,
                ttl_seconds: 30,
            }),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    };
    let subject = manager
        .activate_verified(id, [8; 32], manifest.clone(), [9; 32], 0)
        .unwrap();
    let instance = manager.launch(id, 0).unwrap();
    let field = Field::Application(id, 0, Kind::Number);
    let mut bytes = b"GDS\x02\0\x01\x08\0".to_vec();
    bytes.extend_from_slice(&42i64.to_le_bytes());
    assert!(shell.publish_native(instance, &bytes, 1).is_err());
    shell
        .trusted_applications_mut()
        .set_field_consent(id, 0, true)
        .unwrap();
    assert!(shell.publish_native(instance, &bytes, 1).is_err());
    shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_rule(
            subject,
            Resource::DataShare,
            Rule::new(Mode::Always, None),
            1,
        )
        .unwrap();
    shell.publish_native(instance, &bytes, 1).unwrap();
    assert_eq!(shell.widget_value(field, 2), Ok(Value::Number(42)));
    assert_eq!(shell.widget_value(field, 31), Err(DataError::Expired));
    bytes[5] = 0;
    assert!(shell.publish_native(instance, &bytes, 2).is_err());
    bytes[5] = 1;
    shell
        .trusted_applications_mut()
        .set_field_consent(id, 0, false)
        .unwrap();
    assert_eq!(shell.widget_value(field, 2), Err(DataError::NotShared));
    shell
        .trusted_applications_mut()
        .set_field_consent(id, 0, true)
        .unwrap();
    let mut update = manifest;
    update.version = 2;
    update.fields[0].as_mut().unwrap().label = Text::literal("Nouveau sens");
    shell
        .trusted_applications_mut()
        .activate_verified(id, [8; 32], update, [10; 32], 2)
        .unwrap();
    assert!(!shell.widget_shared(field));
    assert!(shell.publish_native(instance, &bytes, 2).is_err());
}
