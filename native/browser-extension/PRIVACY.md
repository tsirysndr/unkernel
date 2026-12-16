<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Open in Unkernel Sandbox privacy policy

On supported Git hosting sites, the extension reads the hostname and repository path from the current page. It automatically checks public visibility and whether the default branch has a root `flake.nix` by sending a request to that same Git host. The check omits browser credentials and the referring page URL. On Tangled, the extension reads clone metadata from the public page to identify a repository.

When you choose **Open in Sandbox**, **Clone a local copy**, or **Mount files on demand**, the extension opens a tab at `ssh.tsiry-sandratraina.com`. The address includes the repository host and path, the selected distro, and your choice of clone or mount. Unkernel uses these values to open the repository and records the URL, distro, opening mode and visit time in the sandbox site’s local browser storage for the Recent repositories picker. As with other web requests, the receiving service can see your IP address. Your browser may retain the opened URL in its own history.

The extension has no analytics, advertising, or extension-managed history. It does not send Git credentials to Unkernel. Removing the extension stops its automatic repository checks.

For questions about the extension, contact the maintainer at [tsiry.sndr@rocksky.app](mailto:tsiry.sndr@rocksky.app).
