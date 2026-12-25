use ogen_t40_port::gpu::{batch::Batch, dma::Completion, job_event::Slot, memory::Error};
#[path = "support/job_bus.rs"]
mod job_bus;
use job_bus::Bus;

#[derive(Default)]
struct Witness {
    armed: Option<Slot>,
    delivered: bool,
    armed_count: usize,
    retired: usize,
}
impl Completion for Witness {
    fn arm(&mut self) -> Result<(), Error> {
        self.arm_slot(Slot::Fragment)
    }
    fn arm_slot(&mut self, slot: Slot) -> Result<(), Error> {
        assert!(self.armed.is_none());
        self.armed = Some(slot);
        self.armed_count += 1;
        self.delivered = false;
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        Ok(self.delivered)
    }
    fn retire(&mut self) -> Result<(), Error> {
        assert!(self.armed.is_some() && self.delivered);
        self.armed = None;
        self.retired += 1;
        Ok(())
    }
    fn cancel(&mut self) -> Result<(), Error> {
        self.armed = None;
        Ok(())
    }
}
fn plan() -> [(Slot, u64); 3] {
    [
        (Slot::Vertex, 0x100000),
        (Slot::Vertex, 0x1000c0),
        (Slot::Fragment, 0x1001c0),
    ]
}
fn gpu_done(bus: &mut Bus, slot: Slot) {
    bus.words.insert(0x1000, slot.done());
    bus.words.insert(0x1860 + slot.offset(), 0);
}

#[test]
fn three_jobs_yield_and_wait_for_both_gpu_and_cpu_without_idle_io() {
    let mut batch = Batch::new(plan(), true).unwrap();
    let mut bus = Bus::default();
    let mut irq = Witness::default();
    for (index, (slot, _)) in plan().into_iter().enumerate() {
        assert!(batch.preparing());
        let writes = bus.writes.len();
        assert_eq!(
            batch.poll(&mut bus, &mut irq, index as u64 * 100 + 1),
            Ok(false)
        );
        assert_eq!(bus.writes.len() - writes, 7);
        assert_eq!(batch.submitted(), index as u8 + 1);
        assert!(!batch.quiescent());
        for tick in 2..5 {
            assert_eq!(
                batch.poll(&mut bus, &mut irq, index as u64 * 100 + tick),
                Ok(false)
            );
            assert_eq!(bus.writes.len(), writes + 7);
        }
        gpu_done(&mut bus, slot);
        assert_eq!(
            batch.poll(&mut bus, &mut irq, index as u64 * 100 + 5),
            Ok(false)
        );
        assert_eq!(batch.completed(), index as u8);
        irq.delivered = true;
        let reads = bus.reads;
        assert_eq!(
            batch.poll(&mut bus, &mut irq, index as u64 * 100 + 6),
            Ok(index == 2)
        );
        assert_eq!(bus.reads - reads, 8);
        assert_eq!(bus.writes.len(), writes + 8); // ACK, no subsequent START
        assert_eq!(batch.completed(), index as u8 + 1);
        assert!(batch.quiescent());
    }
    assert_eq!((irq.armed_count, irq.retired), (3, 3));
    let before = (bus.reads, bus.writes.len());
    assert_eq!(batch.poll(&mut bus, &mut irq, u64::MAX), Ok(true));
    assert_eq!(before, (bus.reads, bus.writes.len()));
    assert!(core::mem::size_of::<Batch>() <= 160);
}

#[test]
fn every_write_failure_retains_intent_and_prevents_any_following_job() {
    for fail_before in [false, true] {
        for fail in 1..=24 {
            let mut batch = Batch::new(plan(), true).unwrap();
            let mut bus = Bus {
                fail: Some(fail),
                fail_before,
                ..Bus::default()
            };
            let mut irq = Witness::default();
            let mut result = Ok(false);
            for tick in 1..10 {
                if !batch.preparing() {
                    gpu_done(&mut bus, batch.slot());
                    irq.delivered = true;
                }
                result = batch.poll(&mut bus, &mut irq, tick);
                if result.is_err() {
                    break;
                }
            }
            assert_eq!(result, Err(Error::Transport));
            assert_eq!(bus.writes.len(), fail);
            let boundary = (fail - 1) % 8 + 1;
            assert_eq!(batch.quiescent(), boundary != 7);
            let before = (bus.reads, bus.writes.len(), irq.armed_count);
            assert_eq!(
                batch.poll(&mut bus, &mut irq, 100),
                Err(Error::Precondition)
            );
            assert_eq!(before, (bus.reads, bus.writes.len(), irq.armed_count));
        }
    }
}

#[test]
fn a_late_cpu_completion_faults_the_batch_without_advancing_to_the_next_job() {
    let mut batch = Batch::new(plan(), true).unwrap();
    let mut bus = Bus::default();
    let mut irq = Witness::default();
    batch.poll(&mut bus, &mut irq, 10).unwrap();
    gpu_done(&mut bus, Slot::Vertex);
    assert_eq!(batch.poll(&mut bus, &mut irq, 11), Ok(false));
    let writes = bus.writes.len();
    assert_eq!(
        batch.poll(&mut bus, &mut irq, 6_500_010),
        Err(Error::Timeout)
    );
    irq.delivered = true;
    assert_eq!(
        batch.poll(&mut bus, &mut irq, 6_500_011),
        Err(Error::Precondition)
    );
    assert_eq!(writes, bus.writes.len());
    assert_eq!((batch.submitted(), batch.completed()), (1, 0));
    assert!(!batch.quiescent());
}

#[test]
fn all_heads_are_validated_before_any_submission_can_be_prepared() {
    for i in 0..3 {
        for head in [0, 0x48010000, 0x100001, u64::MAX] {
            let mut jobs = plan();
            jobs[i].1 = head;
            assert!(Batch::new(jobs, true).is_err());
        }
    }
}
