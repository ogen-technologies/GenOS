use gen_app_contract::{AppError, AppId};
use gen_store::{catalogue, catalogue_for, compatibility::*};
use serde_json::{Value, json};

fn record(id: u8, abi: u16) -> Value {
    json!({"id": gen_store::hex(&[id;32]), "artifact": "ab".repeat(32),
        "publisher": "cd".repeat(32), "version": "1", "bytes": 1024,
        "name": "Responsive app", "compatibility": {
            "version":1,"architecture":"aarch64","binary":"ogen-elf64-v1",
            "sceneAbi":abi,"surfaces":["compact","windowed"],"adaptation":"host-scene"}})
}
fn encoded(items: Vec<Value>, next: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"version":1,"items":items,"next":next})).unwrap()
}
#[test]
fn listing_details_remain_bounded_and_local_installation_state_is_not_from_the_server() {
    use gen_app_contract::store::Availability;
    let mut item = record(20, 4);
    item["description"] = json!("Une application responsive.");
    item["installedVersion"] = json!(999);
    let listing = catalogue(&encoded(vec![item.clone()], Value::Null))
        .unwrap()
        .items[0]
        .unwrap();
    assert_eq!(listing.description.as_str(), "Une application responsive.");
    assert_eq!(listing.availability(None), Availability::Installable);
    assert_eq!(
        listing.availability(Some((1, listing.artifact))),
        Availability::Installed { version: 1 }
    );
    assert_eq!(
        listing.availability(Some((1, [3; 32]))),
        Availability::Conflict { version: 1 }
    );
    assert_eq!(
        listing.availability(Some((2, [3; 32]))),
        Availability::Installed { version: 2 }
    );
    let mut update = listing;
    update.version = 3;
    assert_eq!(
        update.availability(Some((2, [3; 32]))),
        Availability::UpdateAvailable { version: 2 }
    );
    for invalid in [json!("x".repeat(97)), Value::Null, json!(false)] {
        item["description"] = invalid;
        assert!(catalogue(&encoded(vec![item.clone()], Value::Null)).is_err());
    }
}
#[test]
fn mobile_and_windowed_choose_the_same_verified_architecture_contract() {
    let bytes = encoded(vec![record(20, 2), record(21, 4)], Value::Null);
    assert_eq!(catalogue(&bytes).unwrap().items.iter().flatten().count(), 2);
    let windowed = Target {
        surface: Surface::Windowed,
        ..Target::default()
    };
    assert_eq!(
        catalogue_for(&bytes, windowed)
            .unwrap()
            .items
            .iter()
            .flatten()
            .count(),
        2
    );
    let abi2 = Target {
        scene_abi: 2,
        ..windowed
    };
    let page = catalogue_for(&bytes, abi2).unwrap();
    assert_eq!(page.items[0].unwrap().id, AppId([20; 32]));
    assert!(page.items[1].is_none());
    let x86 = Target {
        architecture: Architecture::X86_64,
        ..windowed
    };
    assert!(
        catalogue_for(&bytes, x86)
            .unwrap()
            .items
            .iter()
            .all(Option::is_none)
    );
}
#[test]
fn cursor_tracks_the_original_order_even_when_every_record_is_filtered() {
    let bytes = encoded(
        vec![record(20, 4), record(21, 4)],
        json!(gen_store::hex(&[21; 32])),
    );
    let target = Target {
        scene_abi: 2,
        ..Target::default()
    };
    let page = catalogue_for(&bytes, target).unwrap();
    assert!(page.items.iter().all(Option::is_none));
    assert_eq!(page.next, Some(AppId([21; 32])));
    let bad = encoded(vec![record(21, 4), record(20, 4)], Value::Null);
    assert!(matches!(
        catalogue_for(&bad, target),
        Err(AppError::Invalid)
    ));
}
#[test]
fn malformed_or_future_profiles_never_turn_into_a_supported_executable() {
    for (field, value) in [
        ("version", json!(2)),
        ("binary", json!("x86-elf")),
        ("architecture", json!("x86_64")),
        ("sceneAbi", json!(7)),
        ("surfaces", json!(["compact", "compact"])),
        ("surfaces", json!([])),
    ] {
        let mut item = record(20, 4);
        item["compatibility"][field] = value;
        assert!(
            catalogue(&encoded(vec![item], Value::Null)).is_err(),
            "{field}"
        );
    }
    let target = Target {
        scene_abi: 7,
        ..Target::default()
    };
    assert!(target.catalogue_path(None).is_err());
}

#[test]
fn studio_program_catalogue_requires_explicit_abi6_engine_admission() {
    let mut item = record(20, 6);
    item["compatibility"]["adaptation"] = json!("viewport-v1");
    item["compatibility"]["viewport"] =
        json!({"minWidth":240,"minHeight":220,"maxWidth":1600,"maxHeight":1200});
    item["compatibility"]["requiredInputs"] = json!(0);
    let bytes = encoded(vec![item], Value::Null);
    assert!(catalogue(&bytes).unwrap().items[0].is_none());
    let target = Target {
        scene_abi: gen_app_contract::PROJECT_ABI_VERSION,
        ..Target::default()
    };
    assert!(target.catalogue_path(None).unwrap().contains("sceneAbi=6"));
    assert!(catalogue_for(&bytes, target).unwrap().items[0].is_some());
}
#[test]
fn legacy_v1_is_retained_only_for_its_original_aarch64_target() {
    let mut item = record(20, 4);
    item.as_object_mut().unwrap().remove("compatibility");
    let bytes = encoded(vec![item], Value::Null);
    assert!(catalogue(&bytes).unwrap().items[0].is_some());
    let target = Target {
        architecture: Architecture::X86_64,
        ..Target::default()
    };
    assert!(catalogue_for(&bytes, target).unwrap().items[0].is_none());
}
#[test]
fn request_path_contains_only_public_enum_and_digest_values() {
    let target = Target {
        surface: Surface::Windowed,
        ..Target::default()
    };
    assert_eq!(
        target.catalogue_path(None).unwrap(),
        "/catalog/v1?architecture=aarch64&sceneAbi=5&surface=windowed&width=480&height=640&inputs=1"
    );
    let path = target.catalogue_path(Some(AppId([20; 32]))).unwrap();
    assert!(path.ends_with(&format!("&after={}", gen_store::hex(&[20; 32]))));
    assert!(path.len() <= 224);
    assert!(target.catalogue_path(Some(AppId::Settings)).is_err());
}

#[test]
fn signed_viewport_projection_filters_architecture_dimensions_and_inputs() {
    let mut item = record(20, 5);
    item["compatibility"]["architecture"] = json!("x86_64");
    item["compatibility"]["adaptation"] = json!("viewport-v1");
    item["compatibility"]["viewport"] =
        json!({"minWidth":240,"minHeight":220,"maxWidth":1600,"maxHeight":1000});
    item["compatibility"]["requiredInputs"] = json!(6);
    let bytes = encoded(vec![item], Value::Null);
    let target = Target {
        architecture: Architecture::X86_64,
        surface: Surface::Windowed,
        width: 800,
        height: 600,
        inputs: 6,
        ..Target::default()
    };
    assert!(catalogue_for(&bytes, target).unwrap().items[0].is_some());
    assert!(
        catalogue_for(
            &bytes,
            Target {
                inputs: 2,
                ..target
            }
        )
        .unwrap()
        .items[0]
            .is_none()
    );
    assert!(
        catalogue_for(
            &bytes,
            Target {
                height: 1200,
                ..target
            }
        )
        .unwrap()
        .items[0]
            .is_some(),
        "a window keeps its signed maximum inside a larger work area"
    );
    assert!(
        catalogue_for(
            &bytes,
            Target {
                height: 200,
                ..target
            }
        )
        .unwrap()
        .items[0]
            .is_none(),
        "the signed minimum still must fit"
    );
    assert!(
        catalogue_for(
            &bytes,
            Target {
                surface: Surface::Compact,
                height: 1200,
                ..target
            }
        )
        .unwrap()
        .items[0]
            .is_none()
    );
    assert!(catalogue(&bytes).unwrap().items[0].is_none());
}
