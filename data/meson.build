# SPDX-License-Identifier: GPL-3.0-or-later

# The desktop file and the metainfo carry the application ID of the profile
# and its name, which is not translated.
of_profile = [
  find_program('sed'),
  '-e', 's|@app_id@|@0@|'.format(app_id),
  '-e', 's|^Name=Beam$|Name=@0@|'.format(app_name),
  '-e', 's|<name>Beam</name>|<name>@0@</name>|'.format(app_name),
  '@INPUT@',
]

desktop_file = i18n.merge_file(
  input: configure_file(
    input: base_id + '.desktop.in',
    output: app_id + '.desktop.in',
    command: of_profile,
    capture: true,
  ),
  output: app_id + '.desktop',
  type: 'desktop',
  po_dir: '../po',
  install: true,
  install_dir: datadir / 'applications',
)
test('validate-desktop', find_program('desktop-file-validate'), args: [desktop_file])

metainfo_file = i18n.merge_file(
  input: configure_file(
    input: base_id + '.metainfo.xml.in',
    output: app_id + '.metainfo.xml.in',
    command: of_profile,
    capture: true,
  ),
  output: app_id + '.metainfo.xml',
  po_dir: '../po',
  install: true,
  install_dir: datadir / 'metainfo',
)
test('validate-metainfo', find_program('appstreamcli'),
  args: ['validate', '--pedantic', '--no-net', '--explain', metainfo_file],
)

# The development icon, with stripes, is installed under its own ID; the
# symbolic icon is the same for both profiles, under the ID of each.
icons_dir = datadir / 'icons' / 'hicolor'
install_data(
  'icons/hicolor/scalable/apps/@0@.svg'.format(app_id),
  install_dir: icons_dir / 'scalable' / 'apps',
)
install_data(
  'icons/hicolor/symbolic/apps/@0@-symbolic.svg'.format(base_id),
  install_dir: icons_dir / 'symbolic' / 'apps',
  rename: '@0@-symbolic.svg'.format(app_id),
)

# Made by build-aux/sounds.py.
install_data('sounds/request.ogg', 'sounds/received.ogg', install_dir: soundsdir)
