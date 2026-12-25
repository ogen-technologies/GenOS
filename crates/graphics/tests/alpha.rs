use gen_graphics::alpha::Runs;
#[test]
fn run_upload_validates_before_writing_and_spans_rows() {
    for bytes in [&[0, 0, 255][..], &[1, 0][..], &[9, 0, 1][..]] {
        assert!(Runs::new(bytes, 8).is_err());
    }
    let mut runs = Runs::new(&[5, 0, 12, 3, 0, 99], 8).unwrap();
    let mut a = [0; 4];
    let mut b = [0; 4];
    runs.fill(&mut a).unwrap();
    runs.fill(&mut b).unwrap();
    assert_eq!(a, [12; 4]);
    assert_eq!(b, [12, 99, 99, 99]);
    assert_eq!(runs.next_alpha(), None);
    assert!(runs.fill(&mut [0; 1]).is_err());
}
