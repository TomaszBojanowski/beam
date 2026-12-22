# SPDX-License-Identifier: GPL-3.0-or-later

# The same folder as plain cargo uses (.cargo/config.toml), so that nothing is
# built twice.
cargo_options = [
  '--manifest-path', meson.project_source_root() / 'Cargo.toml',
  '--target-dir', meson.project_build_root() / 'cargo',
]

if get_option('buildtype') == 'debug'
  rust_target = 'debug'
else
  cargo_options += ['--release']
  rust_target = 'release'
endif

cargo_env = [
  'BEAM_LOCALEDIR=' + localedir,
  'BEAM_SOUNDSDIR=' + soundsdir,
  'BEAM_APP_ID=' + app_id,
]

beam = custom_target(
  'cargo-build',
  build_by_default: true,
  build_always_stale: true,
  output: meson.project_name(),
  console: true,
  install: true,
  install_dir: bindir,
  command: [
    'env', cargo_env,
    cargo, 'build', cargo_options,
    '&&',
    'cp', 'cargo' / rust_target / meson.project_name(), '@OUTPUT@',
  ],
)

test('cargo-test', cargo, args: ['test', cargo_options], env: cargo_env, timeout: 600)
