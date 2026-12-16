<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Submit Open in Unkernel Sandbox

From the repository root, build both archives with `python3 native/browser-extension/package.py vendor/build/browser-extension`. Upload `unkernel-chrome.zip` to the [Chrome Developer Dashboard](https://chrome.google.com/webstore/devconsole) and `unkernel-firefox.zip` to the [Firefox Add-ons Developer Hub](https://addons.mozilla.org/developers/addon/submit/). Choose a public listing for each. For subsequent releases, increment the shared manifest version and upload to the existing listings.

## Listing copy

**Name** — Open in Unkernel Sandbox

**Summary** — Open a public Git repository in a Debian or NixOS browser sandbox. Clone a local copy or mount files on demand with ArtifactFS.

**Description**

Open a public repository and click **Open in Sandbox** to start a Linux terminal (NixOS for repositories with a root `flake.nix`, Debian otherwise) in a new tab. Your checkout opens in `~/repos/<repo>`.

Choose **Clone a local copy** for a regular Git working tree on the sandbox disk. Choose **Mount files on demand** to browse the repository’s default branch through ArtifactFS and fetch file contents as you read them.

Works on GitHub, GitLab.com, Codeberg, SourceHut, Tangled, and the GitLab instances run by GNOME, KDE, freedesktop.org, Debian Salsa, and Alpine Linux.

**Category** — Developer Tools on Chrome, Web Development on Firefox.

**Listing assets** — Use [the store icon](../icons/icon-128.png), [the screenshot of the menu on GitHub](repository-1280x800.png), and [the Chrome promotional tile](promo-440x280.png).

## Privacy and permissions

**Single purpose** — Open the selected public repository in an Unkernel Linux sandbox.

**Site access** — The content script checks public visibility on ten named Git hosts and adds the repository actions to matching pages. The automatic check goes to the current Git host. Selecting an action sends the repository host, path, and mode to Unkernel.

**Chrome disclosures** — Declare web history for the repository URL. All extension code ships inside the ZIP. Git service responses are used as data for the public-visibility check.

**Firefox disclosures** — The manifest declares browsing activity. The ZIP contains the readable JavaScript and CSS as shipped. The Python packager selects the browser manifest and copies the files without transforming the JavaScript.

Publish the [privacy policy](../PRIVACY.md) at a publicly accessible URL before submitting. A public GitHub link to the committed file is suitable once it is available. Supply the publisher account’s monitored contact email in the dashboards.

## Reviewer instructions

1. Open https://github.com/tsirysndr/unkernel while signed out. Look for **Open in Sandbox** at the bottom right.
2. Click the main button. A new tab opens the selected Linux sandbox and clones the repository. Once ready, run `pwd` and `git remote -v` in the terminal.
3. Return to the GitHub page. Click **⋮**, then **Mount files on demand**. A new tab opens the ArtifactFS mount. Run `pwd` and `ls` to inspect the repository.
4. The menu’s **Clone a local copy** action performs the same operation as the main button. Each sandbox requires its browser tab to remain open during the test.
