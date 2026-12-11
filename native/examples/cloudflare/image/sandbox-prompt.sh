# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# /etc/profile.d/kw-prompt.sh of the Cloudflare sandboxes: user@sandbox in
# purple, as in the bsdkrun VMs (native/examples/bsdkrun/images/init.sh).
# Each command is appended to the history at the next prompt, as in the
# Debian image's kw-prompt.sh.

export LANG=${LANG:-C.UTF-8}
PS1='\[\e[38;2;123;110;248m\]\u@sandbox\[\e[0m\]:\w\$ '
case ${PROMPT_COMMAND-} in
*'history -a'*) ;;
*) PROMPT_COMMAND="history -a${PROMPT_COMMAND:+; $PROMPT_COMMAND}" ;;
esac
