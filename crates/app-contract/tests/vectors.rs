use gen_app_contract::{Text, scene::*, vector::*};
fn scene() -> AppScene {
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Vector,
        x: 0,
        y: 0,
        width: 32,
        height: 32,
        text: Text::literal("Activity"),
        value: 1,
    });
    scene
}
#[test]
fn vector_wire_v6_and_control_roundtrip_preserve_old_encodings() {
    let old = AppScene::default();
    let mut bytes = [0; SCENE_BYTES];
    let n = old.encode(&mut bytes).unwrap();
    assert_eq!(&bytes[..5], b"OGSC\x01");
    assert_eq!(AppScene::decode(&bytes[..n]).unwrap(), old);
    let mut s = scene();
    s.animations[0] = Some(Animation {
        node: 1,
        generation: 2,
        control: Control::Seek(320),
    });
    let n = s.encode(&mut bytes).unwrap();
    assert_eq!(&bytes[..5], b"OGSC\x06");
    assert_eq!(AppScene::decode(&bytes[..n]).unwrap(), s);
    for len in 0..n {
        assert!(AppScene::decode(&bytes[..len]).is_err());
    }
    s.clear();
    assert!(s.animations.iter().all(Option::is_none));
}
#[test]
fn atlas_admission_and_animation_targets_are_bounded() {
    let mut s = scene();
    s.nodes[0].as_mut().unwrap().width = 257;
    assert!(s.validate().is_err());
    let mut s = scene();
    s.nodes[0].as_mut().unwrap().width = 256;
    s.nodes[0].as_mut().unwrap().height = 128;
    let mut second = s.nodes[0].unwrap();
    second.id = 2;
    s.nodes[1] = Some(second);
    assert!(s.validate().is_err());
    let mut s = scene();
    s.animations[0] = Some(Animation {
        node: 3,
        generation: 1,
        control: Control::Play,
    });
    assert!(s.validate().is_err());
    assert!(core::mem::size_of::<AppScene>() <= 4096);
}
