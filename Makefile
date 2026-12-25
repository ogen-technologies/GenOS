SHELL := /bin/sh
TARGET := aarch64-unknown-none-softfloat
CARGO ?= cargo
GIC ?= 2
SCREEN ?= default
LAYOUT ?= adaptive
GRAPHICS ?= auto
DEVICE ?= qemu-virt
VARIANT ?=
DEVICE_ARGS = --device '$(DEVICE)' $(if $(VARIANT),--variant '$(VARIANT)',$(if $(filter qemu-virt,$(DEVICE)),--variant 'gic$(GIC)'))
DISPLAY_ARGS = --screen '$(SCREEN)' --layout '$(LAYOUT)'

.PHONY: test test-tools fmt lint kernel run headless sim demo smoke smoke-lock smoke-power smoke-displays smoke-apps smoke-terminal smoke-actions smoke-vectors smoke-store store-verify smoke-backend smoke-graphics verify check-core-architecture verify-core check-elf clean displays display-info devices device-info device-plan package deploy

.PHONY: qemu-pc qemu-mobile qemu-iphone qemu-galaxy qemu-tablet

test:
	$(CARGO) test --locked --offline --workspace --exclude gen-kernel --exclude gen-user-demo --exclude gen-user-counter --exclude gen-user-builtin --exclude gen-project-runner --exclude gen-boot-probe --exclude ogen-uefi-loader

test-tools:
	python3 -m unittest discover -s scripts -p 'test_*.py' -v
	python3 -m unittest discover -s tools/gpu-shaders/tests -v

fmt:
	$(CARGO) fmt --all -- --check
	python3 scripts/device.py fmt --check

lint:
	$(CARGO) clippy --locked --offline --workspace --exclude gen-kernel --exclude gen-user-demo --exclude gen-user-counter --exclude gen-user-builtin --exclude gen-project-runner --exclude gen-boot-probe --exclude ogen-uefi-loader --all-targets -- -D warnings
	python3 scripts/build_kernel.py --gic 2 --features el0-selftest --lint
	python3 scripts/build_kernel.py --gic 3 --features el0-selftest --lint

kernel:
	python3 scripts/device.py build $(DEVICE_ARGS) $(DISPLAY_ARGS)

check-elf:
	python3 scripts/device.py build $(DEVICE_ARGS) $(DISPLAY_ARGS)

run: kernel
	python3 scripts/device.py deploy $(DEVICE_ARGS) $(DISPLAY_ARGS) --graphics $(GRAPHICS) --no-build

headless: kernel
	python3 scripts/device.py deploy $(DEVICE_ARGS) $(DISPLAY_ARGS) --graphics $(GRAPHICS) --headless --no-build

devices:
	python3 scripts/device.py list

device-info:
	python3 scripts/device.py info --device '$(DEVICE)'

.PHONY: device-lab
device-lab:
	python3 tools/device-lab/main.py $(if $(SERIAL),--serial '$(SERIAL)') $(if $(LAB_DEVICE),--device '$(LAB_DEVICE)')

device-plan:
	python3 scripts/device.py plan $(DEVICE_ARGS) $(DISPLAY_ARGS)

package: kernel
	python3 scripts/device.py package $(DEVICE_ARGS) $(DISPLAY_ARGS) --no-build

deploy: run

displays:
	python3 scripts/display_profiles.py --list

display-info:
	python3 scripts/display_profiles.py $(DISPLAY_ARGS)

sim:
	CARGO='$(CARGO)' python3 scripts/run_preview.py $(DISPLAY_ARGS)

demo:
	CARGO='$(CARGO)' python3 scripts/run_preview.py $(DISPLAY_ARGS) -- --demo --output artifacts/ui-preview/frame.ppm
	python3 scripts/export_ui_preview.py artifacts/ui-preview

smoke:
	python3 scripts/smoke.py --matrix --faults

smoke-lock:
	python3 scripts/smoke_lock.py --gic $(GIC) --graphics ramfb --screen 480x800
	python3 scripts/smoke_lock.py --gic $(GIC) --graphics ramfb --screen 480x800 --secure

smoke-power:
	python3 scripts/smoke_system_power.py --gic $(GIC)

smoke-displays:
	python3 scripts/smoke_displays.py --gic $(GIC)

smoke-graphics:
	python3 scripts/smoke_graphics.py --gic $(GIC) --screen $(SCREEN) --graphics virgl --secure

smoke-apps:
	python3 scripts/smoke_apps.py --gic $(GIC)

smoke-terminal:
	python3 scripts/smoke_terminal.py
	python3 scripts/smoke_terminal.py --pc

smoke-actions:
	python3 scripts/smoke_actions.py --gic $(GIC)

smoke-vectors:
	python3 scripts/smoke_vectors.py --gic $(GIC)

smoke-store:
	python3 scripts/smoke_store.py --gic $(GIC)

store-verify:
	$(CARGO) build --locked --offline -p gen-app-tool
	$(CARGO) build --locked --offline --release --target $(TARGET) --target-dir target/user -p gen-user-counter
	npm run store:build
	npm --prefix server/store run format:check
	npm run store:test

smoke-backend:
	python3 scripts/smoke_backend.py

check-core-architecture:
	CARGO='$(CARGO)' python3 scripts/check_core_architecture.py

# Deterministic gates; no wall-clock/FPS thresholds tied to the build host.
verify-core: check-core-architecture
	$(CARGO) test --locked --offline -p gen-vector --features compiler
	$(CARGO) test --locked --offline -p gen-graphics -p gen-hal -p gen-system -p gen-ui -p gen-uix -p gen-terminal -p gen-desktop
	python3 -m unittest discover -s scripts -p 'test_core_*.py' -v
	python3 -m unittest discover -s scripts -p 'test_display_profiles.py' -v
	python3 -m unittest discover -s tools/gpu-shaders/tests -v

verify: check-core-architecture fmt test test-tools lint check-elf smoke smoke-lock

clean:
	$(CARGO) clean

qemu-pc:
	./ogen-qemu pc $(QEMU_ARGS)
qemu-mobile:
	./ogen-qemu mobile $(QEMU_ARGS)
qemu-iphone:
	./ogen-qemu iphone $(QEMU_ARGS)
qemu-galaxy:
	./ogen-qemu galaxy $(QEMU_ARGS)
qemu-tablet:
	./ogen-qemu tablet $(QEMU_ARGS)


.PHONY: check-public source-archive

check-public:
	python3 scripts/public_source.py

source-archive:
	python3 scripts/public_source.py --archive
