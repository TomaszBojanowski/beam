# SPDX-License-Identifier: GPL-3.0-or-later

project(
  'beam',
  version: '0.3.0',
  license: 'GPL-3.0-or-later',
  meson_version: '>= 1.6.0',
)

i18n = import('i18n')
gnome = import('gnome')
python = find_program('python3')

# One version in meson.build, Cargo.toml, Cargo.lock, the newest release of the
# metainfo and the website.
run_command(python, 'tests' / 'versions.py', meson.project_source_root(), check: true)

base_id = 'me.bojanowski.Beam'
# The development profile is another application: its own ID and icon, and in
# Flatpak also its own settings and certificate.
if get_option('profile') == 'development'
  app_id = base_id + '.Devel'
  app_name = 'Beam (Devel)'
else
  app_id = base_id
  app_name = 'Beam'
endif

gtk_dep = dependency('gtk4', version: '>= 4.18')
adw_dep = dependency('libadwaita-1', version: '>= 1.8')

cargo = find_program('cargo')

prefix = get_option('prefix')
bindir = prefix / get_option('bindir')
datadir = prefix / get_option('datadir')
localedir = prefix / get_option('localedir')
soundsdir = datadir / meson.project_name() / 'sounds'

subdir('data')
subdir('po')
subdir('src')

foreach check : ['versions', 'flatpak_manifests', 'website']
  test(check.replace('_', '-'), python,
    args: [meson.project_source_root() / 'tests' / check + '.py', meson.project_source_root()],
  )
endforeach
test('third-party-licenses', python,
  args: [meson.project_source_root() / 'build-aux' / 'third-party-licenses.py', '--check', meson.project_source_root()],
)
test('translations', find_program('sh'),
  args: [meson.project_source_root() / 'tests' / 'translations.sh', meson.project_source_root() / 'po'],
)

# `meson devenv -C build ./src/beam` runs the app without installing it, with
# the translations of the build directory.
devenv = environment()
devenv.set('BEAM_LOCALEDIR', meson.project_build_root() / 'po')
devenv.set('BEAM_SOUNDSDIR', meson.project_source_root() / 'data' / 'sounds')
meson.add_devenv(devenv)

gnome.post_install(
  gtk_update_icon_cache: true,
  update_desktop_database: true,
)

summary({
  'Application ID': app_id,
  'GTK': gtk_dep.version(),
  'libadwaita': adw_dep.version(),
})
