# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
case $- in
*i*) command -v eza >/dev/null 2>&1 && alias ls='eza -l' ;;
esac
