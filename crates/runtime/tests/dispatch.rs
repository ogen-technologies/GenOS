use gen_runtime::dispatch::Queue;

#[test]
fn backpressure_returns_owned_work_and_preserves_fifo_across_wraparound() {
    let mut queue = Queue::<Box<u32>, 2>::new();
    queue.push(Box::new(1)).unwrap();
    queue.push(Box::new(2)).unwrap();
    let rejected = queue.push(Box::new(3)).unwrap_err();
    assert_eq!(*rejected, 3);
    assert_eq!(*queue.pop().unwrap(), 1);
    queue.push(rejected).unwrap();
    assert_eq!(queue.iter().map(|v| **v).collect::<Vec<_>>(), vec![2, 3]);
    assert!(!queue.is_empty());
    assert_eq!(*queue.pop().unwrap(), 2);
    assert_eq!(*queue.pop().unwrap(), 3);
    assert!(queue.is_empty());
    assert!(queue.pop().is_none());
}
