#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Every translation of po/LINGUAS is valid and complete, without fuzzy or
# obsolete (#~) entries and without a comment line of a lone "#", which an
# edit of the flags can leave. After `ninja -C build beam-update-po`,
# `msgattrib --no-obsolete` removes the obsolete entries. Each source file with
# texts is in po/POTFILES.in; the texts of another one would disappear from the
# translations at the next update. In Polish, a one-letter word is followed by a
# hard space, so that it does not end a line.
#
# Usage: translations.sh PO_FOLDER. Without the gettext tools the check is
# skipped (77).
set -eu
po=$1
for tool in msgfmt msgattrib msgcat; do
    if ! command -v "$tool" > /dev/null; then
        echo "$tool not found: the translations cannot be checked"
        exit 77
    fi
done
status=0
for file in $(cd "$po/.." && grep -rlE '\bn?gettext\(' src); do
    if ! grep -qx "$file" "$po/POTFILES.in"; then
        echo "$file has texts, but is not in POTFILES.in"
        status=1
    fi
done
for lang in $(grep -v '^#' "$po/LINGUAS"); do
    file="$po/$lang.po"
    if ! stats=$(LC_ALL=C msgfmt --check --statistics --output-file=/dev/null "$file" 2>&1); then
        echo "$lang.po: $stats"
        status=1
        continue
    fi
    case "$stats" in
        *fuzzy* | *untranslated*)
            echo "$lang.po: $stats"
            status=1
            ;;
    esac
    if [ -n "$(msgattrib --only-obsolete "$file")" ]; then
        echo "$lang.po has obsolete entries (#~)"
        status=1
    fi
    if grep -n '^#$' "$file"; then
        echo "$lang.po has comment lines of a lone #"
        status=1
    fi
done
if msgcat --no-wrap "$po/pl.po" | grep -nP '^msgstr(.*[" \x{A0}„(])[aiouwzAIOUWZ] '; then
    echo "pl.po has one-letter words without a hard space after them"
    status=1
fi
[ $status = 0 ] && echo "every translation is complete, without fuzzy or obsolete entries, and every file with texts is listed"
exit $status
