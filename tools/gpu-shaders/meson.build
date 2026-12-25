executable(
  'ogen-panfrost', 'bridge.c',
  '../src/gallium/drivers/panfrost/pan_nir_lower_sysvals.c',
  '../src/gallium/drivers/panfrost/pan_nir_remove_fragcolor_stores.c',
  include_directories: [inc_include, inc_src, inc_gallium, inc_gallium_aux,
    include_directories('../src/gallium/drivers/panfrost', '../src/panfrost/lib')],
  dependencies: [idep_nir, idep_mesautil, libpanfrost_dep],
  link_with: [libgallium],
  install: false,
)
