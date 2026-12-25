//! Fixed read-only sources. No directory traversal, raw memory or block access.
use ogen_t40_reference_probe::{
    READ_FLAGS,
    retained::{Parser, Summary},
};

pub fn run(fd: usize) -> ! {
    let expected = env!("OGEN_RETAINED_SESSION");
    let mut best = Summary::default();
    let mut found = 0u8;
    for path in [
        c"/sys/fs/pstore/console-ramoops",
        c"/sys/fs/pstore/console-ramoops-0",
        c"/proc/last_kmsg",
    ] {
        let input = super::call(
            56,
            (-100isize) as usize,
            path.as_ptr() as usize,
            READ_FLAGS as usize,
            0,
        );
        if input < 0 {
            continue;
        }
        let Some(mut parser) = Parser::new(expected.as_bytes()) else {
            super::exit(85);
        };
        let mut buffer = [0u8; 4096];
        for _ in 0..64 {
            let count = super::call(
                63,
                input as usize,
                buffer.as_mut_ptr() as usize,
                buffer.len(),
                0,
            );
            if count <= 0 || count as usize > buffer.len() {
                break;
            }
            parser.push(&buffer[..count as usize]);
            buffer.fill(0);
        }
        buffer.fill(0);
        super::call(57, input as usize, 0, 0, 0);
        let result = parser.finish();
        if result.matched {
            found = found.saturating_add(1);
            if result.count > best.count {
                best = result;
            }
        }
    }
    let mode = best.get(0x4f0);
    let progress = best.get(0x31);
    let closed = best.get(0x4f2);
    let charge = best.get(0x4d2);
    let error = best.get(0x498);
    let watchdog = best.get(0x66);
    super::line(
        fd,
        format_args!(
            "OGEN TRACE sources {found} records {} invalid {} mask {:03x}",
            best.count,
            u8::from(best.invalid),
            best.present
        ),
    );
    super::line(
        fd,
        format_args!(
            "Mode {} {} | Progres {} {}",
            mode.a, mode.b, progress.a, progress.b
        ),
    );
    super::line(
        fd,
        format_args!(
            "Phases {} {} {}",
            best.get(0x491).a,
            best.get(0x492).a,
            best.get(0x493).a
        ),
    );
    super::line(
        fd,
        format_args!(
            "Fermeture {} {} | Charge {} {}",
            closed.a, closed.b, charge.a, charge.b
        ),
    );
    super::line(
        fd,
        format_args!("Erreur {:x} {} {}", error.stage, error.a, error.b),
    );
    super::line(
        fd,
        format_args!(
            "Dernier {:x} {} {}",
            best.last.stage, best.last.a, best.last.b
        ),
    );
    super::line(fd, format_args!("Watchdog {} {}", watchdog.a, watchdog.b));
    super::line(fd, format_args!("OGEN TRACE FINAL {}", super::SESSION));
    super::exit(0)
}
