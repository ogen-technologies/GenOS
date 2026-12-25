use gen_graphics::{FrameToken, submission::FrameLease};
use ogen_t40_port::gpu::{
    cache::{Access, Range},
    dma::Completion,
    frame::Frame,
    job_event::Slot,
    memory::{Error, Register, Registers},
};
use std::collections::BTreeMap;
struct Witness;
impl Completion for Witness {
    fn arm_slot(&mut self, _: Slot) -> Result<(), Error> {
        Ok(())
    }
    fn arm(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        Ok(true)
    }
    fn retire(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn cancel(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[derive(Default)]
struct Bus {
    words: BTreeMap<u16, u32>,
    writes: Vec<(u16, u32)>,
    reads: usize,
    fail: Option<usize>,
    before: bool,
    no_clean: bool,
    faults: bool,
    scene_heads: Vec<(u16, u32)>,
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.reads += 1;
        Ok(*self.words.get(&r.offset()).unwrap_or(&0))
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        let offset = r.offset();
        assert!(
            r.permits_stream_write(v)
                || (!self.scene_heads.is_empty()
                    && (self.scene_heads.contains(&(offset, v))
                        || r.permits_raster_write(v)
                        || (offset, v) == (0x2410, 27)))
        );
        self.writes.push((r.offset(), v));
        let fail = self.fail == Some(self.writes.len());
        if fail && self.before {
            return Err(Error::Transport);
        }
        match r.offset() {
            0x1860 | 0x18e0 => {
                self.words
                    .insert(0x1000, if offset == 0x1860 { 1 } else { 2 });
            }
            0x1004 => {
                *self.words.entry(0x1000).or_default() &= !v;
            }
            0x24 => {
                *self.words.entry(0x20).or_default() &= !v;
            }
            0x30 if !self.no_clean => {
                *self.words.entry(0x20).or_default() |= 0x20000;
            }
            _ => {
                self.words.insert(r.offset(), v);
            }
        }
        if fail { Err(Error::Transport) } else { Ok(()) }
    }
}

mod scene {
    use super::*;
    use gen_graphics::{
        Command, Draw, GlyphMap, ImageId, Rect, SceneFrame,
        resources::{Content, Format, SurfaceDescriptor},
        submission::{FrameEvent, FrameQueue, ScanoutEvent},
    };
    use ogen_t40_port::{
        gpu::{
            bifrost::{GPU_ID, GpuRange},
            programs::{CODE_BYTES, Library},
            scene::{
                Binding, Demand, Plan, TEXTURES,
                packets::{Arena, Encoded, Pass, Staging},
                run::{ChainFlags, Progress, Run},
            },
        },
        scanout::stream::{Completion as DisplayCompletion, Stream},
    };

    fn encode(epoch: u64, staging: Staging<'_>) -> Encoded<'_> {
        let mut commands = [Command::EMPTY; 5];
        let mut scene = SceneFrame::new(&mut commands, epoch);
        let retained = Command::Begin {
            target: ImageId::SCENE,
            clear: 0xff000000,
        };
        let quad = Command::Draw(Draw {
            bounds: Rect::new(2, 3, 9, 11),
            clip: Rect::new(0, 0, 32, 32),
            alpha: 255,
            ..Draw::default()
        });
        for command in [retained, quad, retained, Command::EMPTY, quad] {
            scene.push(command);
        }
        let range = |address, size| GpuRange::new(address, size).unwrap();
        let binding = |address, extent, format| {
            Binding::new(
                range(address, 4096),
                0,
                SurfaceDescriptor {
                    width: extent,
                    height: extent,
                    stride_bytes: (extent as usize * 4).next_multiple_of(64),
                    format,
                    content: Content::Public,
                },
                [extent; 2],
            )
            .unwrap()
        };
        let mut bindings = [None; TEXTURES];
        bindings[0] = Some(binding(0x600000, 32, Format::Bgra8));
        bindings[6] = Some(binding(0x601000, 32, Format::Rgba8));
        bindings[8] = Some(binding(0x602000, 1, Format::Rgba8));
        let font = GlyphMap::default();
        let plan = Plan::prepare(
            &scene,
            &bindings,
            &font,
            epoch,
            4,
            Demand {
                draw_batches: 2,
                passes: 3,
                instances: 2,
                instance_bytes: 216,
                vertex_bytes: 576,
            },
        )
        .unwrap();
        let arena = Arena::new(
            range(0x100000, 8192),
            range(0x200000, 4096),
            range(0x300000, 4096),
            range(0x400000, 512 * 1024),
            512 * 1024,
        )
        .unwrap();
        let library = Library::new(GPU_ID, range(0x500000, CODE_BYTES)).unwrap();
        arena.encode(&plan, &library, staging).unwrap()
    }

    fn bus(scene: &Encoded<'_>) -> Bus {
        let scene_heads = scene
            .passes()
            .iter()
            .flat_map(|pass| {
                [
                    (0x1840, Some(pass.fragment_head())),
                    (0x18c0, pass.geometry_head()),
                ]
                .into_iter()
                .filter_map(|(slot, head)| head.map(|head| (slot, head)))
            })
            .collect();
        Bus {
            scene_heads,
            ..Bus::default()
        }
    }

    fn prime() -> (Stream, scanout_bus::Bus) {
        let mut display =
            Stream::new(display_model::topology(None, None).unwrap(), 100, 1).unwrap();
        let mut scanout = scanout_bus::Bus::default();
        display.prime(&mut scanout, 1).unwrap();
        idle(&mut scanout);
        display.poll(&mut scanout, 2).unwrap();
        display.poll(&mut scanout, 3).unwrap();
        display.frame(&mut scanout, 2, 4).unwrap();
        assert!(matches!(
            display.frame(&mut scanout, 2, 5).unwrap(),
            Some(DisplayCompletion::Primed(_))
        ));
        (display, scanout)
    }

    fn idle(scanout: &mut scanout_bus::Bus) {
        scanout.running = false;
        scanout.flow = scanout_bus::IDLE;
    }

    #[test]
    fn a_scene_reaches_scanout_after_every_pass_and_reader_retirement() {
        let (mut display, mut scanout) = prime();
        let mut queue = FrameQueue::new(1);
        let lease = queue.reserve_in(0, display.writable_mask()).unwrap();
        let mut commands = [0; 1024];
        let mut inputs = [0; 128];
        let mut passes = [Pass::default(); 3];
        let scene = encode(
            0,
            Staging {
                commands: &mut commands,
                inputs: &mut inputs,
                passes: &mut passes,
            },
        );
        let mut gpu = bus(&scene);
        let mut flags = ChainFlags::default();
        let mut run = Run::new(scene, lease, &mut flags, 5, 13_000_000).unwrap();
        queue.publish(lease).unwrap();
        let display_writes = scanout.writes.len();
        let mut now = 5;
        loop {
            now += 1;
            assert!(now < 50);
            let writes = gpu.writes.len();
            let progress = run.poll(&mut gpu, &mut Witness, now).unwrap();
            assert!(gpu.writes.len() - writes <= 7);
            if progress == Progress::Rendered {
                break;
            }
            assert!(run.take_published().is_none());
            assert!(queue.completed().is_none());
        }
        assert_eq!(scanout.writes.len(), display_writes);
        let values = |register| {
            gpu.writes
                .iter()
                .filter(|(offset, _)| *offset == register)
                .map(|(_, value)| *value)
                .collect::<Vec<_>>()
        };
        assert_eq!(values(0x18d8), [0x83b00, 0x83300]);
        assert_eq!(values(0x1858), [0x83b00, 0x83300, 0x83b00]);
        assert_eq!(values(0x2410), [27; 3]);
        assert_eq!(values(0x30), [8; 3]);
        display
            .submit_rendered(&mut scanout, run.take_published().unwrap(), now)
            .unwrap();
        assert!(run.take_published().is_none());
        idle(&mut scanout);
        display.poll(&mut scanout, now + 1).unwrap();
        display.poll(&mut scanout, now + 2).unwrap();
        assert!(display.frame(&mut scanout, 2, now + 3).unwrap().is_none());
        assert!(queue.completed().is_none());
        let Some(DisplayCompletion::Accepted {
            lease: accepted, ..
        }) = display.frame(&mut scanout, 2, now + 4).unwrap()
        else {
            panic!("missing ordered scanout retirement");
        };
        assert_eq!(accepted, lease);
        queue
            .event(FrameEvent {
                token: accepted.token,
                rendered: true,
                scanout: ScanoutEvent::Accepted,
            })
            .unwrap();
        assert_eq!(queue.completed(), Some(lease.token));
    }

    #[test]
    fn revocation_drains_the_active_pass_and_retires_the_unshown_lease() {
        let (mut display, mut scanout) = prime();
        let mut queue = FrameQueue::new(1);
        let lease = queue.reserve_in(0, display.writable_mask()).unwrap();
        queue.publish(lease).unwrap();
        let mut commands = [0; 1024];
        let mut inputs = [0; 128];
        let mut passes = [Pass::default(); 3];
        let scene = encode(
            0,
            Staging {
                commands: &mut commands,
                inputs: &mut inputs,
                passes: &mut passes,
            },
        );
        let mut gpu = bus(&scene);
        let mut flags = ChainFlags::default();
        let mut run = Run::new(scene, lease, &mut flags, 5, 13_000_000).unwrap();
        assert_eq!(run.poll(&mut gpu, &mut Witness, 6), Ok(Progress::Working));
        queue.invalidate(1).unwrap();
        run.revoke();
        display.invalidate(&mut scanout, 1, 7).unwrap();
        idle(&mut scanout);
        display.poll(&mut scanout, 8).unwrap();
        assert_eq!(
            display.poll(&mut scanout, 9).unwrap(),
            Some(DisplayCompletion::Stopped)
        );
        let mut progress = Progress::Working;
        for now in 7..25 {
            progress = run.poll(&mut gpu, &mut Witness, now).unwrap();
            assert!(run.take_published().is_none());
            if progress == Progress::Revoked {
                break;
            }
            assert!(run.take_retired().is_none());
        }
        assert_eq!(progress, Progress::Revoked);
        assert_eq!(
            gpu.writes
                .iter()
                .filter(|(offset, _)| *offset == 0x2410)
                .count(),
            1
        );
        assert_eq!(run.take_retired(), Some(lease));
        assert!(run.take_retired().is_none());
        queue
            .event(FrameEvent {
                token: lease.token,
                rendered: true,
                scanout: ScanoutEvent::Discarded,
            })
            .unwrap();
        assert!(queue.completed().is_none());
        assert_eq!(
            queue.reserve_in(1, 1 << lease.output).unwrap().output,
            lease.output
        );
    }

    #[test]
    fn a_timeout_on_a_later_pass_keeps_the_entire_scene_unpublished() {
        let mut commands = [0; 1024];
        let mut inputs = [0; 128];
        let mut passes = [Pass::default(); 3];
        let scene = encode(
            0,
            Staging {
                commands: &mut commands,
                inputs: &mut inputs,
                passes: &mut passes,
            },
        );
        let mut gpu = bus(&scene);
        let mut flags = ChainFlags::default();
        let mut run = Run::new(scene, lease(), &mut flags, 0, 13_000_000).unwrap();
        // Retire the first pass, then lose the clean event in the next one.
        for now in 1..=11 {
            assert_eq!(run.poll(&mut gpu, &mut Witness, now), Ok(Progress::Working));
        }
        gpu.no_clean = true;
        for now in 12..=21 {
            assert_eq!(run.poll(&mut gpu, &mut Witness, now), Ok(Progress::Working));
        }
        assert_eq!(
            run.poll(&mut gpu, &mut Witness, 6_500_000),
            Err(Error::Timeout)
        );
        run.revoke();
        assert!(run.take_published().is_none());
        assert!(run.take_retired().is_none());
        let writes = gpu.writes.len();
        assert_eq!(
            run.poll(&mut gpu, &mut Witness, 6_500_001),
            Err(Error::Precondition)
        );
        assert_eq!(gpu.writes.len(), writes);
    }
}
impl Access for Bus {
    fn check_faults(&mut self) -> Result<(), Error> {
        if self.faults {
            Err(Error::Fault)
        } else {
            Ok(())
        }
    }
}

mod compositor {
    use super::*;
    use gen_boot::Region;
    use gen_graphics::{
        Command, Draw, GraphicsBackend, GraphicsError, ImageId, ImagePixels, ImageUpload,
        Primitive, Rect, SceneFrame, device::Compositor, supervisor::Recovery,
    };
    use ogen_t40_port::{
        gpu::scene::{
            Demand,
            assets::Upload,
            device::{Device, Hardware},
            layout::{Configuration, Layout, Mapping},
            packets::Pass,
        },
        scanout::{stream::Stream, update::ORIGINAL},
    };
    use std::{cell::Cell, rc::Rc};

    #[derive(Default)]
    struct Control {
        upload_calls: Cell<usize>,
        upload_mapping: Cell<Option<Mapping>>,
        now: Cell<u64>,
        mmio_ticks: Cell<u64>,
        display_calls: Cell<usize>,
        display_enabled: Cell<bool>,
        display_addresses: Cell<[u32; 2]>,
        held_idle: Cell<bool>,
        display_fault: Cell<bool>,
        erased: Cell<u64>,
        erasure_blocked: Cell<bool>,
        held_frame: Cell<bool>,
        waiting_frame: Cell<bool>,
        gpu_fault: Cell<bool>,
        gpu_retired: Cell<bool>,
        irq_retired: Cell<bool>,
        power_pending: Cell<u8>,
        power_retired: Cell<bool>,
        power_fault: Cell<bool>,
        #[cfg(feature = "lab-pixel-readback")]
        public_capture: Cell<bool>,
        #[cfg(feature = "lab-pixel-readback")]
        captures: Cell<usize>,
        #[cfg(feature = "lab-pixel-readback")]
        fragment_state: Cell<[u64; 10]>,
        #[cfg(feature = "lab-pixel-readback")]
        command_base: Cell<u64>,
        #[cfg(feature = "lab-pixel-readback")]
        geometry_head: Cell<u32>,
        #[cfg(feature = "lab-pixel-readback")]
        public_packets: std::cell::RefCell<Vec<u64>>,
        #[cfg(feature = "lab-pixel-readback")]
        public_overrides: std::cell::RefCell<std::collections::BTreeMap<usize, u32>>,
        #[cfg(feature = "lab-pixel-readback")]
        public_positions: Cell<Option<[[u32; 4]; 4]>>,
    }

    struct Model {
        control: Rc<Control>,
        gpu: Bus,
        irq: Witness,
        display: scanout_bus::Bus,
        commands: [u64; 1024],
        inputs: [u32; 128],
    }

    impl Hardware for Model {
        type Gpu = Bus;
        type JobIrq = Witness;
        type Display = scanout_bus::Bus;

        #[cfg(feature = "lab-pixel-readback")]
        fn sample_public(
            &mut self,
            mapping: Mapping,
            offsets: &[usize],
            pixels: &mut [u32],
        ) -> Result<(), GraphicsError> {
            if !self.control.public_capture.get() {
                return Err(GraphicsError::Unsupported);
            }
            for (&at, pixel) in offsets.iter().zip(pixels) {
                assert!(at.is_multiple_of(4) && at + 4 <= mapping.physical.size as usize);
                use ogen_t40_port::gpu::scene::layout::Use;
                *pixel = match mapping.purpose {
                    Use::Commands => self
                        .control
                        .public_overrides
                        .borrow()
                        .get(&at)
                        .copied()
                        .unwrap_or((self.commands[at / 8] >> ((at % 8) * 8)) as u32),
                    Use::Inputs => self.inputs[at / 4],
                    Use::Varyings => self
                        .control
                        .public_positions
                        .get()
                        .map_or(at as u32, |p| p[at / 16][at % 16 / 4]),
                    Use::Output(0..=2) => at as u32,
                    _ => panic!("unapproved public diagnostic mapping"),
                };
            }
            self.control.captures.set(self.control.captures.get() + 1);
            Ok(())
        }

        fn erasure_allowed(&self) -> bool {
            !self.control.erasure_blocked.get()
        }

        fn now(&self) -> u64 {
            self.control.now.get()
        }
        fn gpu(&mut self, pass: Pass) -> (&mut Bus, &mut Witness) {
            #[cfg(feature = "lab-pixel-readback")]
            self.control
                .geometry_head
                .set(pass.geometry_head().unwrap_or(0));
            self.gpu.scene_heads.clear();
            self.gpu.scene_heads.push((0x1840, pass.fragment_head()));
            if let Some(head) = pass.geometry_head() {
                self.gpu.scene_heads.push((0x18c0, head));
            }
            if self.control.gpu_fault.get() {
                self.gpu.words.insert(0x20, 1);
            }
            (&mut self.gpu, &mut self.irq)
        }
        fn display(&mut self) -> &mut scanout_bus::Bus {
            self.control
                .display_calls
                .set(self.control.display_calls.get() + 1);
            self.control
                .now
                .set(self.control.now.get() + self.control.mmio_ticks.get());
            if self.display.enable == 0 && !self.control.held_idle.get() {
                self.display.running = false;
                self.display.flow = scanout_bus::IDLE;
            }
            if self.control.display_fault.get() {
                self.display.status = ogen_t40_port::scanout::frame_irq::ERRORS;
            }
            &mut self.display
        }
        fn frame_event(&mut self) -> Result<Option<(u32, u64)>, GraphicsError> {
            if self.control.held_frame.get() || !self.control.waiting_frame.replace(false) {
                Ok(None)
            } else {
                assert!(self.display.running);
                Ok(Some((2, self.now())))
            }
        }
        fn frame_window(&mut self, armed: bool) -> Result<(), GraphicsError> {
            self.control.display_enabled.set(self.display.enable == 1);
            self.control.display_addresses.set(self.display.addresses);
            self.control.waiting_frame.set(armed);
            Ok(())
        }
        fn staging(
            &mut self,
            commands: Mapping,
            _: Mapping,
        ) -> Result<(&mut [u64], &mut [u32]), GraphicsError> {
            #[cfg(feature = "lab-pixel-readback")]
            self.control.command_base.set(commands.virtual_start);
            let _ = commands;
            assert_eq!(self.gpu.words.get(&0x1000).copied().unwrap_or(0), 0);
            Ok((&mut self.commands, &mut self.inputs))
        }
        fn upload(&mut self, target: Mapping, upload: &Upload<'_>) -> Result<(), GraphicsError> {
            assert!(!target.purpose.contains_scene_data());
            upload.stage(&mut [0; 4096])?;
            self.control
                .upload_calls
                .set(self.control.upload_calls.get() + 1);
            self.control.upload_mapping.set(Some(target));
            Ok(())
        }
        fn erase(&mut self, area: Region) -> Result<(), GraphicsError> {
            assert!(!self.control.erasure_blocked.get());
            assert!(!self.display.running);
            assert_eq!(self.gpu.words.get(&0x1000).copied().unwrap_or(0), 0);
            assert_eq!(self.gpu.words.get(&0x20).copied().unwrap_or(0), 0);
            self.control
                .erased
                .set(self.control.erased.get() + area.size);
            Ok(())
        }
        fn publish(&mut self) {
            #[cfg(feature = "lab-pixel-readback")]
            self.control.public_packets.replace(self.commands.to_vec());
            #[cfg(feature = "lab-pixel-readback")]
            self.control
                .fragment_state
                .set(self.commands[56..66].try_into().unwrap());
        }
        fn retire_gpu(&mut self) -> Result<bool, GraphicsError> {
            assert!(!self.display.running);
            assert!(!self.control.gpu_retired.replace(true));
            Ok(true)
        }
        fn retire_display_irq(&mut self) -> Result<bool, GraphicsError> {
            assert!(self.control.gpu_retired.get());
            assert_eq!(self.display.addresses, ORIGINAL);
            assert!(self.display.running);
            assert!(!self.control.waiting_frame.get());
            self.control.irq_retired.set(true);
            Ok(true)
        }
        fn finish_service(&mut self) -> Result<(), GraphicsError> {
            assert!(
                self.control.gpu_retired.get()
                    && self.control.irq_retired.get()
                    && self.control.power_retired.get()
            );
            Ok(())
        }
        fn retire_power(&mut self) -> Result<bool, GraphicsError> {
            assert!(self.control.gpu_retired.get() && self.control.irq_retired.get());
            if self.control.power_fault.get() {
                return Err(GraphicsError::DeviceLost);
            }
            let pending = self.control.power_pending.get();
            if pending != 0 {
                self.control.power_pending.set(pending - 1);
                return Ok(false);
            }
            self.control.power_retired.set(true);
            Ok(true)
        }
    }

    type Graphics = Compositor<Device<Model>>;

    fn begin() -> (Graphics, Rc<Control>, u64) {
        begin_with_upload_delay(0)
    }
    fn begin_with_upload_delay(upload_delay: u64) -> (Graphics, Rc<Control>, u64) {
        begin_mode(upload_delay, false)
    }
    fn begin_mode(upload_delay: u64, live: bool) -> (Graphics, Rc<Control>, u64) {
        let layout = Layout::claim_public(
            Region::new(0x48000000, 0x3000000).unwrap(),
            Region::new(0x48200000, 0x2000000).unwrap(),
            [],
            Region::new(0x7f140000, 0xdb0000).unwrap(),
            Configuration {
                logical: [8, 8],
                atlas: [1, 1],
                logo: 1,
                demand: Demand {
                    passes: 4,
                    draw_batches: 4,
                    instances: 4,
                    instance_bytes: 512,
                    vertex_bytes: 2304,
                },
                tiler_heap_bytes: 4 * 1024 * 1024,
            },
        )
        .unwrap();
        let private_bytes = layout
            .mappings()
            .filter(|map| map.purpose.contains_scene_data())
            .map(|map| map.physical.size)
            .sum();
        let control = Rc::new(Control::default());
        let model = Model {
            control: control.clone(),
            gpu: Bus::default(),
            irq: Witness,
            display: scanout_bus::Bus {
                live_addresses: live,
                ..Default::default()
            },
            commands: [0; 1024],
            inputs: [0; 128],
        };
        let topology = display_model::topology(None, None).unwrap();
        let stream = if live {
            Stream::new_live(topology, 100, 1)
        } else {
            Stream::new(topology, 100, 1)
        }
        .unwrap();
        let mut device = Device::new(layout, model, stream).unwrap();
        device.start().unwrap();
        let mut gfx = Compositor::new(device, 1).unwrap();
        for (id, width, logical, pixels, glyphs) in [
            (ImageId::WALLPAPER, 8, 8, ImagePixels::Xrgb(&[0; 64]), None),
            (
                ImageId::FONT,
                1,
                1,
                ImagePixels::Alpha(&[0]),
                Some(gen_graphics::GlyphMap(&[(0, 0, 1, 1)])),
            ),
            (ImageId::LOGO, 1, 28, ImagePixels::Rgba(&[0; 4]), None),
        ] {
            control.now.set(control.now.get() + upload_delay);
            if upload_delay != 0 && id == ImageId::FONT {
                gfx.invalidate(2).unwrap();
            }
            assert_eq!(gfx.completed().unwrap(), None);
            assert!(!gfx.available().unwrap());
            gfx.upload(ImageUpload {
                id,
                width,
                height: width,
                logical_width: logical,
                logical_height: logical,
                pixels,
                glyphs,
            })
            .unwrap();
        }
        (gfx, control, private_bytes)
    }

    #[test]
    fn wallpaper_updates_reuse_the_public_reservation_and_wait_for_active_readers() {
        let (mut gfx, control, _) = begin();
        settle(&mut gfx, &control);
        let pixels = [0x123456; 64];
        let upload = |logical| ImageUpload {
            id: ImageId::WALLPAPER,
            width: 8,
            height: 8,
            logical_width: logical,
            logical_height: 8,
            pixels: ImagePixels::Xrgb(&pixels),
            glyphs: None,
        };
        gfx.upload(upload(8)).unwrap();
        let mapping = control.upload_mapping.get().unwrap();
        let count = control.upload_calls.get();
        gfx.upload(upload(8)).unwrap();
        assert_eq!(control.upload_mapping.get(), Some(mapping));
        assert_eq!(control.upload_calls.get(), count + 1);
        assert_eq!(gfx.upload(upload(7)), Err(GraphicsError::Invalid));
        assert_eq!(control.upload_calls.get(), count + 1);
        let token = scene(&mut gfx, 0);
        assert_eq!(gfx.upload(upload(8)), Err(GraphicsError::Busy));
        assert_eq!(control.upload_calls.get(), count + 1);
        present(&mut gfx, &control, token);
        settle(&mut gfx, &control);
        gfx.upload(upload(8)).unwrap();
        assert_eq!(control.upload_mapping.get(), Some(mapping));
    }

    #[test]
    fn short_device_exchange_defers_bulk_erasure_without_releasing_private_outputs() {
        use gen_graphics::device::RenderDevice as _;
        let (mut gfx, control, bytes) = begin_mode(0, true);
        control.erasure_blocked.set(true);
        for _ in 0..32 {
            tick(&control);
            assert_eq!(gfx.completed().unwrap(), None);
            assert!(!gfx.available().unwrap());
        }
        assert_eq!(control.erased.get(), 0);
        assert_eq!(gfx.device_mut().next_service_us(), None);
        assert_eq!(gfx.device_mut().writable_outputs(), 0);
        control.erasure_blocked.set(false);
        settle(&mut gfx, &control);
        assert_eq!(control.erased.get(), bytes);
        let token = scene(&mut gfx, 0);
        present(&mut gfx, &control, token);
        assert!(control.display_enabled.get());
        control.erasure_blocked.set(true);
        gfx.invalidate(1).unwrap();
        let calls = control.display_calls.get();
        for _ in 0..32 {
            tick(&control);
            assert_eq!(gfx.completed().unwrap(), None);
        }
        assert!(control.display_calls.get() > calls);
        assert!(!control.display_enabled.get());
        assert_eq!(control.erased.get(), bytes);
        assert_eq!(gfx.device_mut().writable_outputs(), 0);
        assert_eq!(gfx.device_mut().next_service_us(), None);
        control.erasure_blocked.set(false);
        settle(&mut gfx, &control);
        assert_eq!(control.erased.get(), 2 * bytes);
        let token = scene(&mut gfx, 1);
        present(&mut gfx, &control, token);
        assert_eq!(gfx.device_mut().accepted(), 2);
    }

    #[cfg(feature = "lab-pixel-readback")]
    #[test]
    fn public_pixel_capture_needs_exact_retired_frame_bounds_epoch_and_boot_scope() {
        let (mut gfx, control, _) = begin_mode(0, true);
        settle(&mut gfx, &control);
        let token = scene(&mut gfx, 0);
        let points = [[2, 3], [799, 1279]];
        let mut pixels = [0; 2];
        assert_eq!(
            gfx.device_mut().sample_public(token, &points, &mut pixels),
            Err(GraphicsError::Invalid)
        );
        present(&mut gfx, &control, token);
        assert_eq!(
            gfx.device_mut().sample_public(token, &points, &mut pixels),
            Err(GraphicsError::Unsupported)
        );
        control.public_capture.set(true);
        gfx.device_mut()
            .sample_public(token, &points, &mut pixels)
            .unwrap();
        assert_eq!(pixels, [3 * 3200 + 8, 1279 * 3200 + 799 * 4]);
        for point in [[800, 0], [0, 1280], [u32::MAX, u32::MAX]] {
            assert_eq!(
                gfx.device_mut().sample_public(token, &[point], &mut [0]),
                Err(GraphicsError::Invalid)
            );
        }
        assert_eq!(
            gfx.device_mut()
                .sample_public(token, &[[0, 0]; 513], &mut [0; 513]),
            Err(GraphicsError::Invalid)
        );
        let second = scene(&mut gfx, 0);
        assert_eq!(
            gfx.device_mut().sample_public(token, &points, &mut pixels),
            Err(GraphicsError::Invalid)
        );
        present(&mut gfx, &control, second);
        assert_eq!(
            gfx.device_mut().sample_public(token, &points, &mut pixels),
            Err(GraphicsError::Invalid)
        );
        gfx.invalidate(1).unwrap();
        assert_eq!(
            gfx.device_mut().sample_public(second, &points, &mut pixels),
            Err(GraphicsError::Invalid)
        );
        settle(&mut gfx, &control);
        assert_eq!(
            gfx.device_mut().sample_public(second, &points, &mut pixels),
            Err(GraphicsError::Invalid)
        );
        assert_eq!(control.captures.get(), 1);
    }

    #[cfg(feature = "lab-pixel-readback")]
    #[test]
    fn public_chain_controls_keep_draws_and_dependencies_and_reset_after_revocation() {
        use ogen_t40_port::gpu::scene::packets::PublicChain;
        fn submit(gfx: &mut Graphics, epoch: u64) -> FrameToken {
            let mut commands = [Command::EMPTY; 4];
            let mut frame = SceneFrame::new(&mut commands, epoch);
            frame.push(Command::EMPTY);
            for textured in [false, true, false] {
                frame.push(Command::Draw(Draw {
                    primitive: if textured {
                        Primitive::Image
                    } else {
                        Primitive::Rounded
                    },
                    bounds: Rect::new(0, 0, 8, 8),
                    clip: Rect::new(0, 0, 8, 8),
                    image: if textured {
                        ImageId::LOGO
                    } else {
                        ImageId::OUTPUT
                    },
                    source: Rect::new(0, 0, 28, 28),
                    alpha: 255,
                    ..Draw::default()
                }));
            }
            gfx.submit(&frame).unwrap()
        }
        // Decode actual linked packets, not a separately constructed header.
        fn packets(control: &Control) -> (Vec<u64>, Vec<usize>) {
            let base = control.command_base.get();
            let raw = control.public_packets.borrow();
            let mut address = u64::from(control.geometry_head.get());
            let start = ((address - base) / 8) as usize;
            let mut headers = Vec::new();
            for i in 0..3 {
                let v = ((address - base) / 8) as usize;
                let t = ((raw[v + 3] - base) / 8) as usize;
                assert_eq!((raw[v + 2] >> 1) & 0x7f, 5);
                assert_eq!((raw[t + 2] >> 1) & 0x7f, 7);
                assert_eq!((raw[v + 2] >> 16) & 0xffff, i * 2 + 1);
                assert_eq!((raw[t + 2] >> 16) & 0xffff, i * 2 + 2);
                assert_eq!(raw[t + 2] >> 32, (i * 2 + 1) | ((i * 2) << 16));
                headers.extend([v + 2 - start, t + 2 - start]);
                address = raw[t + 3];
            }
            assert_eq!(address, 0);
            (raw[start..].to_vec(), headers)
        }
        let (mut gfx, control, _) = begin_mode(0, true);
        settle(&mut gfx, &control);
        assert_eq!(
            gfx.device_mut().set_public_chain(PublicChain::Serial),
            Err(GraphicsError::Invalid)
        );
        let token = submit(&mut gfx, 0);
        present(&mut gfx, &control, token);
        let (baseline, headers) = packets(&control);
        let baseline_fragment = control.fragment_state.get();
        assert_eq!(
            gfx.device_mut().set_public_chain(PublicChain::Serial),
            Err(GraphicsError::Unsupported)
        );
        control.public_capture.set(true);
        for (chain, serial, prefetch, invalidate, late) in [
            (PublicChain::Serial, true, false, false, false),
            (PublicChain::Prefetch, false, true, false, false),
            (PublicChain::SerialPrefetch, true, true, false, false),
            (PublicChain::InvalidateTiler, false, false, true, false),
            (PublicChain::LateFragments, false, false, false, true),
            (
                PublicChain::InvalidateLateFragments,
                false,
                false,
                true,
                true,
            ),
            (PublicChain::Baseline, false, false, false, false),
        ] {
            gfx.device_mut().set_public_chain(chain).unwrap();
            let token = submit(&mut gfx, 0);
            assert_eq!(
                gfx.device_mut().set_public_chain(PublicChain::Baseline),
                Err(GraphicsError::Invalid)
            );
            present(&mut gfx, &control, token);
            let (actual, actual_headers) = packets(&control);
            assert_eq!(actual_headers, headers);
            let mut expected = baseline.clone();
            for (i, pair) in headers.chunks_exact(2).enumerate() {
                if invalidate {
                    expected[pair[1]] |= 1 << 9;
                }
                if serial {
                    expected[pair[0]] |= (i as u64 * 2) << 32;
                }
                if prefetch {
                    for &at in pair {
                        expected[at] &= !0x800;
                    }
                }
            }
            assert_eq!(actual, expected, "only declared header fields may differ");
            let mut fragment = baseline_fragment;
            if late {
                fragment[2] = (fragment[2] & !(0x3f << 19)) | (3 << 21) | (3 << 23);
            }
            assert_eq!(control.fragment_state.get(), fragment);
        }
        gfx.device_mut()
            .set_public_chain(PublicChain::InvalidateLateFragments)
            .unwrap();
        gfx.invalidate(1).unwrap();
        assert_eq!(
            gfx.device_mut().set_public_chain(PublicChain::Serial),
            Err(GraphicsError::Invalid)
        );
        settle(&mut gfx, &control);
        let token = submit(&mut gfx, 1);
        present(&mut gfx, &control, token);
        assert_eq!(packets(&control).0, baseline);
        assert_eq!(control.fragment_state.get(), baseline_fragment);
    }

    #[cfg(feature = "lab-pixel-readback")]
    #[test]
    fn flat_fragment_intervention_needs_public_retirement_and_resets_on_revocation() {
        let (mut gfx, control, _) = begin_mode(0, true);
        settle(&mut gfx, &control);
        assert_eq!(
            gfx.device_mut().set_public_flat_fragment(true),
            Err(GraphicsError::Invalid)
        );
        let token = scene(&mut gfx, 0);
        present(&mut gfx, &control, token);
        let normal = control.fragment_state.get();
        assert_eq!(
            gfx.device_mut().set_public_flat_fragment(true),
            Err(GraphicsError::Unsupported)
        );
        control.public_capture.set(true);
        gfx.device_mut().set_public_flat_fragment(true).unwrap();
        let token = scene(&mut gfx, 0);
        assert_eq!(
            gfx.device_mut().set_public_flat_fragment(false),
            Err(GraphicsError::Invalid)
        );
        present(&mut gfx, &control, token);
        let flat = control.fragment_state.get();
        assert_eq!(
            flat[0],
            normal[0] - 1536 + ogen_t40_port::gpu::programs::USED_BYTES as u64
        );
        assert_eq!(
            flat[1], 0,
            "no varying, attribute, texture or sampler reads"
        );
        assert_eq!(flat[2] & 0xff, 0, "no uniforms");
        assert_eq!(flat[8], 0xf0122122_00000a00, "opaque replacement");
        gfx.device_mut().set_public_flat_fragment(false).unwrap();
        let token = scene(&mut gfx, 0);
        present(&mut gfx, &control, token);
        assert_eq!(control.fragment_state.get(), normal);
        gfx.device_mut().set_public_flat_fragment(true).unwrap();
        gfx.invalidate(1).unwrap();
        assert_eq!(
            gfx.device_mut().set_public_flat_fragment(true),
            Err(GraphicsError::Invalid)
        );
        settle(&mut gfx, &control);
        let token = scene(&mut gfx, 1);
        present(&mut gfx, &control, token);
        assert_eq!(
            control.fragment_state.get(),
            normal,
            "revocation clears the intervention"
        );
    }

    #[cfg(feature = "lab-pixel-readback")]
    #[test]
    fn public_mesh_reads_all_corners_and_rejects_foreign_or_cyclic_links() {
        let (mut gfx, control, _) = begin_mode(0, true);
        settle(&mut gfx, &control);
        let token = scene(&mut gfx, 0);
        assert!(matches!(
            gfx.device_mut().audit_public_mesh(token),
            Err(GraphicsError::Invalid)
        ));
        present(&mut gfx, &control, token);
        assert!(matches!(
            gfx.device_mut().audit_public_mesh(token),
            Err(GraphicsError::Unsupported)
        ));
        control.public_capture.set(true);
        let vertex = (u64::from(control.geometry_head.get()) - control.command_base.get()) as usize;
        let tiler = (control.public_packets.borrow()[(vertex + 24) / 8]
            - control.command_base.get()) as usize;
        control
            .public_overrides
            .borrow_mut()
            .extend([(vertex, 1), (tiler, 1)]);
        let mut positions = [
            [0.0f32, 240.0, 0.5, 1.0],
            [800.0, 240.0, 0.5, 1.0],
            [0.0, 1040.0, 0.5, 1.0],
            [800.0, 1040.0, 0.5, 1.0],
        ]
        .map(|p| p.map(f32::to_bits));
        control.public_positions.set(Some(positions));
        let audit = gfx.device_mut().audit_public_mesh(token).unwrap();
        assert_eq!(
            (
                audit.batches,
                audit.vertices,
                audit.bad_positions,
                audit.bad_jobs
            ),
            (1, 4, 0, 0)
        );
        assert_eq!(audit.first_bad, u32::MAX);
        positions[1][0] = 0x7fc00001;
        control.public_positions.set(Some(positions));
        let audit = gfx.device_mut().audit_public_mesh(token).unwrap();
        assert_eq!(
            (audit.bad_positions, audit.first_bad, audit.nonfinite),
            (1, 1, 1)
        );
        assert_eq!(audit.actual[0], 0x7fc00001);
        control.public_positions.set(None);
        for (offset, value) in [
            (vertex + 24, u32::MAX),
            (vertex + 32, u32::MAX),
            (tiler + 144, u32::MAX),
            (tiler + 24, control.geometry_head.get()),
            (tiler + 72, u32::MAX),
        ] {
            control.public_overrides.borrow_mut().insert(offset, value);
            assert!(matches!(
                gfx.device_mut().audit_public_mesh(token),
                Err(GraphicsError::Invalid | GraphicsError::Capacity)
            ));
            control.public_overrides.borrow_mut().remove(&offset);
        }
        let captures = control.captures.get();
        let second = scene(&mut gfx, 0);
        assert!(matches!(
            gfx.device_mut().audit_public_mesh(token),
            Err(GraphicsError::Invalid)
        ));
        present(&mut gfx, &control, second);
        assert!(matches!(
            gfx.device_mut().audit_public_mesh(token),
            Err(GraphicsError::Invalid)
        ));
        gfx.invalidate(1).unwrap();
        assert!(matches!(
            gfx.device_mut().audit_public_mesh(second),
            Err(GraphicsError::Invalid)
        ));
        assert_eq!(control.captures.get(), captures);
    }

    #[cfg(feature = "lab-pixel-readback")]
    #[test]
    fn public_geometry_capture_restricts_token_final_pass_and_boot_scope() {
        let (mut gfx, control, _) = begin_mode(0, true);
        settle(&mut gfx, &control);
        let token = scene(&mut gfx, 0);
        assert_eq!(
            gfx.device_mut().sample_public_geometry(token, 0),
            Err(GraphicsError::Invalid)
        );
        assert_eq!(
            gfx.device_mut().sample_public_varyings(token, 0),
            Err(GraphicsError::Invalid)
        );
        present(&mut gfx, &control, token);
        assert_eq!(
            gfx.device_mut().sample_public_geometry(token, 0),
            Err(GraphicsError::Unsupported)
        );
        assert_eq!(
            gfx.device_mut().sample_public_varyings(token, 0),
            Err(GraphicsError::Unsupported)
        );
        control.public_capture.set(true);
        let values = gfx.device_mut().sample_public_geometry(token, 0).unwrap();
        // Model memory contains word byte offsets, not GPU-executed vertices.
        assert_eq!(&values[2..6], &[0, 4, 8, 12]);
        assert_eq!(&values[6..10], &[48, 52, 56, 60]);
        assert_eq!(&values[10..14], &[64, 68, 72, 76]);
        assert_eq!(&values[14..], &[0, 0]);
        assert_eq!(
            gfx.device_mut().sample_public_varyings(token, 0).unwrap(),
            core::array::from_fn(|n| 64 + n as u32 * 4)
        );
        let captures = control.captures.get();
        for batch in [1, usize::MAX] {
            assert_eq!(
                gfx.device_mut().sample_public_geometry(token, batch),
                Err(GraphicsError::Invalid)
            );
            assert_eq!(
                gfx.device_mut().sample_public_varyings(token, batch),
                Err(GraphicsError::Invalid)
            );
        }
        let second = scene(&mut gfx, 0);
        assert_eq!(
            gfx.device_mut().sample_public_geometry(token, 0),
            Err(GraphicsError::Invalid)
        );
        assert_eq!(
            gfx.device_mut().sample_public_varyings(token, 0),
            Err(GraphicsError::Invalid)
        );
        present(&mut gfx, &control, second);
        assert_eq!(
            gfx.device_mut().sample_public_geometry(token, 0),
            Err(GraphicsError::Invalid)
        );
        assert_eq!(
            gfx.device_mut().sample_public_varyings(token, 0),
            Err(GraphicsError::Invalid)
        );
        gfx.invalidate(1).unwrap();
        assert_eq!(
            gfx.device_mut().sample_public_geometry(second, 0),
            Err(GraphicsError::Invalid)
        );
        assert_eq!(
            gfx.device_mut().sample_public_varyings(second, 0),
            Err(GraphicsError::Invalid)
        );
        assert_eq!(control.captures.get(), captures);
    }

    #[test]
    fn live_scanout_runs_the_real_compositor_and_still_stops_before_private_erasure() {
        let (mut gfx, control, bytes) = begin_mode(0, true);
        settle(&mut gfx, &control);
        control.mmio_ticks.set(1);
        for _ in 0..32 {
            let token = scene(&mut gfx, 0);
            present(&mut gfx, &control, token);
            assert!(control.display_enabled.get());
        }
        assert_eq!(gfx.device_mut().accepted(), 32);
        assert_eq!(control.erased.get(), bytes);
        gfx.invalidate(1).unwrap();
        settle(&mut gfx, &control);
        assert_eq!(control.erased.get(), 2 * bytes);
        let token = scene(&mut gfx, 1);
        present(&mut gfx, &control, token);
        assert_eq!(gfx.device_mut().accepted(), 33);
        let mut drain = gfx.begin_recovery();
        for _ in 0..512 {
            tick(&control);
            drain = gfx.device_mut().recover();
            if drain != Recovery::Pending {
                break;
            }
        }
        assert_eq!(drain, Recovery::Ready);
        assert!(
            control.gpu_retired.get() && control.irq_retired.get() && control.power_retired.get()
        );
    }

    #[test]
    fn slow_cold_asset_uploads_do_not_consume_a_display_retirement_deadline() {
        let (mut gfx, control, bytes) = begin_with_upload_delay(1000);
        assert_eq!(control.erased.get(), 0);
        assert!(gfx.device_mut().finish_service().is_err());
        settle(&mut gfx, &control);
        assert_eq!(control.erased.get(), bytes);
        assert!(gfx.available().unwrap());
    }

    #[test]
    fn the_initial_security_epoch_is_established_through_the_shared_compositor() {
        let (mut gfx, control, _) = begin();
        settle(&mut gfx, &control);
        let mut commands = [Command::EMPTY; 1];
        let frame = SceneFrame::new(&mut commands, 1);
        assert_eq!(gfx.submit(&frame), Err(GraphicsError::Invalid));
        gfx.invalidate(1).unwrap();
        settle(&mut gfx, &control);
        let token = scene(&mut gfx, 1);
        present(&mut gfx, &control, token);
        assert_eq!(gfx.device_mut().accepted(), 1);
    }

    #[test]
    fn render_a_free_output_while_predecessors_wait_for_display_retirement() {
        for revoke_after in [None, Some(0), Some(1), Some(8), Some(16), Some(32)] {
            let (mut gfx, c, bytes) = begin_mode(0, true);
            settle(&mut gfx, &c);
            let first = scene(&mut gfx, 0);
            present(&mut gfx, &c, first);
            c.held_frame.set(true);
            let second = scene(&mut gfx, 0);
            for _ in 0..64 {
                tick(&c);
                assert_eq!(gfx.completed().unwrap(), None);
                if gfx.available().unwrap() {
                    break;
                }
            }
            assert!(
                gfx.available().unwrap(),
                "a third output is independent of the retained readers"
            );
            assert_eq!(gfx.device_mut().accepted(), 1);
            let third = scene(&mut gfx, 0);
            assert!(!gfx.available().unwrap());
            for _ in 0..revoke_after.unwrap_or(32) {
                tick(&c);
                assert_eq!(gfx.completed().unwrap(), None);
            }
            assert!(
                !gfx.available().unwrap(),
                "two unaccepted leases exhaust the bounded pipeline"
            );
            if revoke_after.is_some() {
                gfx.invalidate(1).unwrap();
                c.held_frame.set(false);
                settle(&mut gfx, &c);
                assert_eq!(c.erased.get(), 2 * bytes);
                assert_eq!(
                    gfx.device_mut().accepted(),
                    1,
                    "neither abandoned frame may become visible"
                );
                let cover = scene(&mut gfx, 1);
                present(&mut gfx, &c, cover);
            } else {
                c.held_frame.set(false);
                present(&mut gfx, &c, second);
                present(&mut gfx, &c, third);
                assert_eq!(gfx.device_mut().accepted(), 3);
                assert_eq!(c.erased.get(), bytes);
            }
        }
    }

    fn tick(control: &Control) {
        control.now.set(control.now.get() + 1);
    }

    fn settle(gfx: &mut Graphics, control: &Control) {
        for _ in 0..512 {
            if gfx.available().unwrap() {
                assert_eq!(gfx.device_mut().next_service_us(), None);
                return;
            }
            assert!(gfx.device_mut().next_service_us().is_some());
            tick(control);
            assert_eq!(gfx.completed().unwrap(), None);
        }
        panic!("renderer did not become available");
    }

    fn scene(gfx: &mut Graphics, epoch: u64) -> FrameToken {
        let mut commands = [Command::EMPTY; 4];
        let mut frame = SceneFrame::new(&mut commands, epoch);
        let bounds = Rect::new(0, 0, 8, 8);
        frame.push(Command::Begin {
            target: ImageId(9),
            clear: 0xff000000,
        });
        frame.push(Command::Draw(Draw {
            bounds,
            clip: bounds,
            alpha: 255,
            ..Draw::default()
        }));
        frame.push(Command::EMPTY);
        frame.push(Command::Draw(Draw {
            primitive: Primitive::Layer,
            bounds,
            clip: bounds,
            image: ImageId(9),
            source: bounds,
            alpha: 255,
            ..Draw::default()
        }));
        gfx.submit(&frame).unwrap()
    }

    fn present(gfx: &mut Graphics, control: &Control, token: FrameToken) {
        for _ in 0..64 {
            assert!(gfx.device_mut().next_service_us().is_some());
            tick(control);
            if let Some(presented) = gfx.completed().unwrap() {
                assert_eq!(presented, token);
                return;
            }
        }
        panic!("missing scene acknowledgement");
    }

    #[test]
    fn compositor_resumes_in_new_epoch_after_revoking_running_and_switching_frames() {
        let (mut gfx, c, bytes) = begin();
        assert!(!gfx.available().unwrap());
        settle(&mut gfx, &c);
        c.mmio_ticks.set(1);
        assert_eq!(c.erased.get(), bytes);
        let first = scene(&mut gfx, 0);
        present(&mut gfx, &c, first);
        scene(&mut gfx, 0);
        tick(&c);
        assert_eq!(gfx.completed().unwrap(), None); // first job started
        gfx.invalidate(1).unwrap();
        settle(&mut gfx, &c);
        assert_eq!(c.erased.get(), 2 * bytes);
        c.held_frame.set(true);
        scene(&mut gfx, 1);
        for _ in 0..64 {
            if c.waiting_frame.get() {
                break;
            }
            tick(&c);
            assert_eq!(gfx.completed().unwrap(), None);
        }
        assert!(c.waiting_frame.get());
        gfx.invalidate(2).unwrap();
        assert!(!c.waiting_frame.get());
        settle(&mut gfx, &c);
        assert_eq!(c.erased.get(), 3 * bytes);
        c.held_frame.set(false);
        let next = scene(&mut gfx, 2);
        present(&mut gfx, &c, next);
    }

    #[test]
    fn ready_display_restarts_in_the_render_completion_turn_but_waits_for_frame_irqs() {
        let (mut gfx, c, _) = begin();
        settle(&mut gfx, &c);
        c.mmio_ticks.set(1);
        // A real counter advances while MMIO runs, without yielding to another
        // kernel turn. Hold both frame IRQs: publication cannot retire a lease.
        c.held_frame.set(true);
        for sequence in 0..16 {
            let token = scene(&mut gfx, 0);
            for _ in 0..64 {
                let calls = c.display_calls.get();
                tick(&c);
                assert_eq!(gfx.completed().unwrap(), None);
                if c.display_calls.get() != calls {
                    assert_eq!(c.display_calls.get() - calls, 3);
                    assert!(
                        c.display_enabled.get(),
                        "no disabled interval across kernel turns"
                    );
                    assert!(c.waiting_frame.get());
                    break;
                }
            }
            let timing = gfx.device_mut().publication_timing();
            assert_eq!(timing.count, sequence + 1);
            assert_eq!((timing.min_ticks, timing.max_ticks), (3, 3));
            assert_eq!(timing.total_ticks, 3 * (sequence + 1));
            assert_eq!(gfx.device_mut().accepted(), sequence);
            assert!(!gfx.available().unwrap());
            tick(&c);
            assert_eq!(gfx.completed().unwrap(), None);
            c.held_frame.set(false);
            tick(&c);
            assert_eq!(gfx.completed().unwrap(), None, "one frame is insufficient");
            tick(&c);
            assert_eq!(gfx.completed().unwrap(), Some(token));
            c.held_frame.set(true);
        }
        let calls = c.display_calls.get();
        for _ in 0..16 {
            tick(&c);
            assert_eq!(gfx.completed().unwrap(), None);
            assert_eq!(gfx.device_mut().next_service_us(), None);
        }
        assert_eq!(c.display_calls.get(), calls, "idle does no display polling");
        assert!(core::mem::size_of::<ogen_t40_port::gpu::scene::device::PublicationTiming>() <= 32);
    }

    #[test]
    fn stationary_counter_yields_instead_of_restarting_or_spinning() {
        let (mut gfx, c, _) = begin();
        settle(&mut gfx, &c);
        let token = scene(&mut gfx, 0);
        for _ in 0..64 {
            tick(&c);
            let calls = c.display_calls.get();
            assert_eq!(gfx.completed().unwrap(), None);
            if c.display_calls.get() != calls {
                break;
            }
        }
        let addresses = c.display_addresses.get();
        for _ in 0..16 {
            let calls = c.display_calls.get();
            assert_eq!(gfx.completed().unwrap(), None);
            assert_eq!(c.display_calls.get() - calls, 2);
            assert!(!c.display_enabled.get());
            assert_eq!(c.display_addresses.get(), addresses);
            assert_eq!(gfx.device_mut().publication_timing().count, 0);
        }
        present(&mut gfx, &c, token);
        assert_eq!(gfx.device_mut().publication_timing().count, 1);
    }

    #[test]
    fn delayed_display_still_quarantines_on_timeout_or_late_fault() {
        for fault in [false, true] {
            let (mut gfx, c, _) = begin();
            settle(&mut gfx, &c);
            let first = scene(&mut gfx, 0);
            present(&mut gfx, &c, first);
            c.mmio_ticks.set(1);
            c.held_idle.set(true);
            let original = c.display_addresses.get();
            let timing = gfx.device_mut().publication_timing();
            scene(&mut gfx, 0);
            let mut failed = false;
            for _ in 0..64 {
                tick(&c);
                let calls = c.display_calls.get();
                let result = gfx.completed();
                assert!(c.display_calls.get() - calls <= 3);
                if result.is_err() {
                    failed = true;
                    break;
                }
                assert_eq!(result.unwrap(), None);
                assert_eq!(c.display_addresses.get(), original);
                if fault && !c.display_enabled.get() {
                    c.display_fault.set(true);
                }
            }
            assert!(failed);
            assert_eq!(gfx.device_mut().publication_timing().count, timing.count);
            assert_eq!(gfx.begin_recovery(), Recovery::Unavailable);
            assert!(!c.gpu_retired.get());
        }
    }

    #[test]
    fn cpu_fallback_waits_for_gpu_retirement_erasure_and_restored_scanout() {
        let (mut gfx, c, bytes) = begin();
        settle(&mut gfx, &c);
        scene(&mut gfx, 0);
        tick(&c);
        assert_eq!(gfx.completed().unwrap(), None);
        c.power_pending.set(5);
        assert_eq!(gfx.begin_recovery(), Recovery::Pending);
        for _ in 0..512 {
            tick(&c);
            match gfx.device_mut().recover() {
                Recovery::Ready => {
                    assert_eq!(c.erased.get(), bytes * 2);
                    assert!(c.gpu_retired.get() && c.irq_retired.get());
                    assert!(c.power_retired.get());
                    assert_eq!(c.power_pending.get(), 0);
                    gfx.device_mut().finish_service().unwrap();
                    assert!(gfx.completed().is_err());
                    return;
                }
                Recovery::Pending => {}
                Recovery::Unavailable => panic!("healthy device failed to retire"),
            }
        }
        panic!("recovery did not complete");
    }

    #[test]
    fn uncertain_electrical_retirement_blocks_cpu_fallback_after_dma_erasure() {
        let (mut gfx, c, bytes) = begin();
        settle(&mut gfx, &c);
        c.power_fault.set(true);
        assert_eq!(gfx.begin_recovery(), Recovery::Pending);
        for _ in 0..512 {
            tick(&c);
            match gfx.device_mut().recover() {
                Recovery::Ready => panic!("uncertain power cannot authorize CPU reuse"),
                Recovery::Pending => {}
                Recovery::Unavailable => {
                    assert_eq!(c.erased.get(), bytes * 2);
                    assert!(c.gpu_retired.get() && c.irq_retired.get());
                    assert!(!c.power_retired.get());
                    assert!(gfx.device_mut().finish_service().is_err());
                    return;
                }
            }
        }
        panic!("lost power acknowledgement did not fail closed");
    }

    #[test]
    fn uncertain_gpu_retains_all_storage_and_blocks_fallback() {
        let (mut gfx, c, bytes) = begin();
        settle(&mut gfx, &c);
        scene(&mut gfx, 0);
        tick(&c);
        assert_eq!(gfx.completed().unwrap(), None);
        c.gpu_fault.set(true);
        tick(&c);
        assert!(gfx.completed().is_err());
        assert_eq!(gfx.begin_recovery(), Recovery::Unavailable);
        assert_eq!(gfx.device_mut().recover(), Recovery::Unavailable);
        assert_eq!(c.erased.get(), bytes);
        assert!(!c.gpu_retired.get() && !c.irq_retired.get());
    }
}
fn lease() -> FrameLease {
    FrameLease {
        output: 0,
        token: FrameToken {
            generation: 1,
            epoch: 0,
            sequence: 1,
        },
    }
}
fn frame(l: FrameLease) -> Result<Frame, Error> {
    Frame::new(
        l,
        [
            (Slot::Fragment, 0x100000),
            (Slot::Fragment, 0x100040),
            (Slot::Fragment, 0x100080),
        ],
        true,
        Range::Stream,
    )
}
fn step(f: &mut Frame, b: &mut Bus, now: u64) -> Result<bool, Error> {
    let writes = b.writes.len();
    let result = f.poll(b, &mut Witness, now);
    assert!(b.writes.len() - writes <= 7);
    result
}
#[test]
fn publication_requires_all_jobs_drain_and_fresh_clean_then_moves_once() {
    let mut f = frame(lease()).unwrap();
    let mut b = Bus::default();
    for t in 1..=12 {
        assert_eq!(step(&mut f, &mut b, t), Ok(false));
        assert!(f.take_published().is_none());
        if t == 6 {
            assert!(f.jobs_quiescent());
            assert_eq!(f.completed_jobs(), 3);
        }
    }
    assert_eq!(step(&mut f, &mut b, 13), Ok(true));
    assert_eq!(
        &b.writes[24..],
        &[
            (0x2410, 23),
            (0x2414, 0),
            (0x2418, 2),
            (0x2418, 5),
            (0x24, 0x20000),
            (0x30, 8),
            (0x24, 0x20000)
        ]
    );
    assert_eq!(f.take_published().unwrap().lease(), lease());
    assert!(f.take_published().is_none());
    let before = (b.reads, b.writes.len());
    assert_eq!(step(&mut f, &mut b, u64::MAX), Ok(true));
    assert_eq!(before, (b.reads, b.writes.len()));
    assert!(core::mem::size_of::<Frame>() <= 256);
}
#[test]
fn every_publication_write_failure_is_terminal_before_and_after_transport_loss() {
    for before in [false, true] {
        for fail in 1..=31 {
            let mut f = frame(lease()).unwrap();
            let mut b = Bus {
                before,
                fail: Some(fail),
                ..Bus::default()
            };
            let mut result = Ok(false);
            for now in 1..=14 {
                result = step(&mut f, &mut b, now);
                if result.is_err() {
                    break;
                }
            }
            assert_eq!(result, Err(Error::Transport), "write {fail}");
            assert!(f.faulted());
            assert!(!f.published());
            assert!(f.take_published().is_none());
            let before = (b.reads, b.writes.len());
            assert_eq!(step(&mut f, &mut b, 100), Err(Error::Precondition));
            assert_eq!(before, (b.reads, b.writes.len()));
        }
    }
}
#[test]
fn time_reversal_at_each_active_stage_cannot_issue_a_command() {
    for stage in 1..13 {
        let mut f = frame(lease()).unwrap();
        let mut b = Bus::default();
        for now in 10..10 + stage {
            assert_eq!(step(&mut f, &mut b, now), Ok(false));
        }
        let before = (b.reads, b.writes.len());
        assert_eq!(step(&mut f, &mut b, 9), Err(Error::Clock));
        assert_eq!(before, (b.reads, b.writes.len()));
        assert!(f.take_published().is_none());
    }
}
#[test]
fn missing_clean_or_as_fault_never_turns_job_completion_into_publication() {
    let mut f = frame(lease()).unwrap();
    let mut b = Bus {
        no_clean: true,
        ..Bus::default()
    };
    for now in 1..=20 {
        assert_eq!(step(&mut f, &mut b, now), Ok(false));
    }
    assert!(f.jobs_quiescent());
    assert_eq!(f.completed_jobs(), 3);
    assert_eq!(step(&mut f, &mut b, 6_500_020), Err(Error::Timeout));
    assert!(f.take_published().is_none());
    for stage in 6..13 {
        let mut f = frame(lease()).unwrap();
        let mut b = Bus::default();
        for now in 1..=stage {
            assert_eq!(step(&mut f, &mut b, now), Ok(false));
        }
        b.faults = true;
        assert_eq!(step(&mut f, &mut b, 100), Err(Error::Fault));
        assert!(f.take_published().is_none());
    }
}
#[test]
fn invalid_lease_never_constructs_a_frame() {
    let l = lease();
    for invalid in [
        FrameLease { output: 3, ..l },
        FrameLease {
            token: FrameToken {
                generation: 0,
                ..l.token
            },
            ..l
        },
        FrameLease {
            token: FrameToken {
                sequence: 0,
                ..l.token
            },
            ..l
        },
    ] {
        assert!(matches!(frame(invalid), Err(Error::Precondition)));
    }
}

#[path = "support/display_model.rs"]
mod display_model;
#[path = "support/scanout_bus.rs"]
mod scanout_bus;
#[test]
fn revoked_gpu_completion_cannot_publish_to_display_in_new_epoch() {
    use ogen_t40_port::scanout::{
        stream::{Completion, Stream},
        update::Error as DisplayError,
    };
    let mut display = Stream::new(display_model::topology(None, None).unwrap(), 100, 1).unwrap();
    let mut b = scanout_bus::Bus::default();
    display.prime(&mut b, 1).unwrap();
    b.running = false;
    b.flow = scanout_bus::IDLE;
    display.poll(&mut b, 2).unwrap();
    display.poll(&mut b, 3).unwrap();
    display.frame(&mut b, 2, 4).unwrap();
    assert!(matches!(
        display.frame(&mut b, 2, 5).unwrap(),
        Some(Completion::Primed(_))
    ));
    let mut gpu = Bus::default();
    let mut f = frame(lease()).unwrap();
    assert_eq!(step(&mut f, &mut gpu, 1), Ok(false)); // GPU active when revoked
    display.invalidate(&mut b, 1, 6).unwrap();
    b.running = false;
    b.flow = scanout_bus::IDLE;
    display.poll(&mut b, 7).unwrap();
    assert_eq!(display.poll(&mut b, 8).unwrap(), Some(Completion::Stopped));
    for now in 2..=13 {
        step(&mut f, &mut gpu, now).unwrap();
    }
    let completion = f.take_published().unwrap();
    let counts = (b.reads, b.writes.len());
    assert_eq!(
        display.submit_rendered(&mut b, completion, 20),
        Err(DisplayError::Ownership)
    );
    assert_eq!(counts, (b.reads, b.writes.len()));
    assert_eq!(display.writable_mask(), 7); // retirement is still not private erasure
}
