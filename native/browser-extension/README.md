<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Open in Unkernel Sandbox

On a public repository on GitHub, Codeberg, SourceHut, Tangled, GitLab.com, or the GNOME, KDE, freedesktop.org, Debian Salsa and Alpine Linux GitLab instances, click **Open in Sandbox** to clone onto the sandbox disk. Open **⋮** for **Clone a local copy** or **Mount files on demand**. A new tab boots NixOS when the default branch contains a root `flake.nix`, or Debian otherwise, and opens a terminal in `~/repos/<repo>`. With **Mount files on demand**, ArtifactFS serves the repository’s default branch and fetches file contents as you read them. The extension checks public visibility anonymously. Browser login credentials are never passed to the sandbox.

Repository sandboxes start Bash with Neofetch, zoxide and Atuin disabled. Run `source /etc/unkernel-extras.bash` to enable all three for the current shell. Debian repository shells also use plain `ls` until you source the extras file to enable `ls='eza -l'`. Debian and NixOS reuse their usual cached disk images.

## Install

- **Chrome** — Extract [the Chrome ZIP](https://ssh.tsiry-sandratraina.com/try/unkernel-chrome.zip). In `chrome://extensions`, enable **Developer mode**, click **Load unpacked**, and select the extracted directory.
- **Firefox** — Download [the Firefox ZIP](https://ssh.tsiry-sandratraina.com/try/unkernel-firefox.zip). In `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on** and select the ZIP. Temporary installation lasts until Firefox restarts.

Reload any repository tabs that were open during installation. To build both archives locally, run `python3 native/browser-extension/package.py /tmp/unkernel-extensions` from the repository root.

## Store submission

See the [store listing and reviewer instructions](store/SUBMISSION.md) and the [extension privacy policy](PRIVACY.md).
