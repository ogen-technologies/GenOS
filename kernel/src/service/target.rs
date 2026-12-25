//! One source of execution capabilities for native loading and Store queries.
use crate::platform;
use gen_hal::Platform;

pub(crate) fn execution_target() -> gen_runtime::ExecutionTarget {
    let content = gen_ui::layout::application::AppLayout::new(
        gen_ui::HEIGHT as i32,
        gen_app_contract::scene::ViewChrome::default(),
    )
    .content;
    let windowed = platform::Active::windowed_workspace();
    let (width, height) = if windowed {
        if gen_ui::layout::desktop::ENABLED {
            gen_desktop::windows::desktop_client_capacity(
                gen_ui::WIDTH as i32,
                gen_ui::HEIGHT as i32,
            )
        } else {
            gen_desktop::windows::client_capacity(gen_ui::WIDTH as i32, gen_ui::HEIGHT as i32)
        }
        .expect("admitted desktop client capacity")
    } else {
        (gen_ui::WIDTH as u16, content.h as u16)
    };
    gen_runtime::ExecutionTarget {
        architecture: if cfg!(target_arch = "x86_64") {
            gen_app_contract::ExecutableArchitecture::X86_64
        } else {
            gen_app_contract::ExecutableArchitecture::Aarch64
        },
        surface: if windowed {
            gen_app_contract::SURFACE_WINDOWED
        } else {
            gen_app_contract::SURFACE_COMPACT
        },
        width,
        height,
        inputs: platform::Active::application_input_capabilities(),
    }
}
