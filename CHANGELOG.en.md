# Changelog

[简体中文](CHANGELOG.md) · **English**

This file lists the changes you will notice in each version, newest first. Versions follow [Semantic Versioning](https://semver.org/): before 1.0, a minor version bump (0.x) may bring incompatible changes, which are noted in that version. Each version's heading gives the version number and release date (changes not yet released go into a section marked "unreleased" at the top, which gets its date on release), and its changes are grouped into Added, Changed, Fixed and Security (empty groups are left out; the first version is summarized by area instead). Any change to the anonymous usage statistics collected is noted in the version that makes it. For downloading and installing, see [Installation](README.en.md#installation) in the README.

## 0.3.15 (unreleased)

### Added

- Inline terminal images via the Kitty graphics protocol (direct `t=d` transmission): works with tools such as `kitten icat`, `chafa`, `yazi`, and `viu`, supporting PNG / RGBA / RGB / grayscale formats, chunked payloads, source-rectangle cropping, all three z-index layers (below background, below text, above text), Unicode virtual placeholders (`U=1`), scrollback tracking, and multi-frame animations; for safety and bounded memory, local file, temporary file, and shared-memory transmission media (`t=f`, `t=t`, `t=s`) stay disabled, per-screen image storage is capped at 64 MiB, and PNG decoding enforces strict size and dimension limits.
- Grapheme cluster mode (DEC 2027) enabled by default with full composite color emoji rendering: skin-tone modifiers (`👍🏻`, `☝🏻`), ZWJ sequences (`👨‍👩‍👧‍👦`, `❤️‍🔥`), regional-indicator flags (`🇨🇳`), keycaps (`1️⃣`), and VS16 presentation selectors (`❤️`, `✔️`) align cleanly as single grapheme clusters, and IME preedit width uses the same grapheme cluster calculation.
- Expanded cross-platform in-app updates: alongside the Windows installer and macOS `.app` bundles, Windows portable (x64 / arm64), Linux AppImage (x64 / arm64), and Linux `.tar.gz` (x64 / arm64) builds now support on-demand download, minisign and SHA-512 verification, and in-place replacement with restart directly from the update dialog:
  - **Windows portable**: extracts and checks PE architecture, then swaps bundled program files and license notices after exit (rolling back on error while leaving `data`, `portable.txt`, and user files untouched);
  - **Linux AppImage**: verifies ELF architecture, atomically replaces the running AppImage in place (preserving `~/.local/bin/termlet` symlinks and desktop shortcuts), and clears AppImage mount environment variables on relaunch;
  - **Linux `.tar.gz`**: extracts and verifies ELF architecture, swaps managed files in place (rolling back on error, preserving user files, and refreshing the desktop entry/icons via `install.sh` if previously installed from that directory);
  - All in-place updaters gracefully fall back to revealing the verified package in the system file manager when the target directory is not writable; Linux deb / rpm continue to update via the system package manager.

### Changed

- Replaced the terminal emulation backend (`alacritty_terminal`) with `libghostty-vt 1.1.0` via an in-repo thin C FFI crate (shipping official prebuilt `ghostty-vt.dll` alongside `Termlet.exe` on Windows, and statically linking `libghostty-vt.a` on macOS and Linux with no extra shared libraries):
  - Nearly 2× higher VT parsing throughput, lower output-to-frame and key-to-echo latency, and ~5× faster viewport snapshot generation;
  - Native Kitty keyboard protocol stacks and DEC 2031 color-scheme notifications, plus idle incremental scrollback compression that substantially cuts resident memory on long-running sessions;
  - Removed `alacritty_terminal` and the legacy protocol workaround layer, reducing Rust dependencies.
- Increased the New/Edit Host dialog height (`32rem → 38rem`, still clamping cleanly to shorter windows) so the General tab fits without scrolling at the default window size; bounded `termlet --script` / `--input` file reads to 1 MiB upfront instead of loading oversized files into memory first.

### Fixed

- Fixed a cloud-sync bug where clearing the last saved secret on a host referenced by a port forward (for example when switching from password to SSH Agent auth) could resurrect the deleted password on the next sync.
- Fixed SFTP transfer, online editor, and terminal file-transfer edge cases: resuming a directory download no longer silently skips a second remote file whose normalized local name matches an already-downloaded file of the same size and mtime (e.g. `a:b.txt` and `a_b.txt`); directory retries verify `.termlet-part` file identity instead of overwriting unrelated partial files; online editor saves abort on `lstat` errors rather than replacing a symlink; ZModem / trzsz and SFTP collision numbering now trims long stems on character boundaries to stay within filename length limits.
- Hardened in-app updates and the Linux installer script: macOS in-place updates now stage the copy on the same volume before atomically swapping so an interrupted copy never strands the previous `.app`; Linux `.tar.gz` and Windows portable updates keep the backup directory intact if any rollback restore fails; deleting a downloaded update package externally resets the status so you can re-download without restarting; `install.sh --uninstall` checks desktop-entry ownership before removing menu entries and icons.
- Fixed multi-window and desktop safety paths: `termlet exec --terminal` now picks the most recently opened terminal across all windows by open order, refuses to inject probes when the terminal is known to be busy or already has input, and preserves genuine leading blank lines from POSIX commands; "Restart & install" now uses the same quit confirmation checks as normal quit (covering unsaved Settings drafts, running batch jobs, and active backups/restores); batch tab closing respects Settings backup/restore guards; deleting a group assigns fresh root sort keys (and drag-reordering repairs any legacy colliding key runs).
- Fixed Telnet and serial sessions staying apparently online when the writer fails while the reader is idle, Host Tools log viewer mistaking `insufficient permissions` inside normal log lines for a permission denial, scheduled backup pruning potentially removing a freshly written backup when future-dated backup filenames exist, and incremental terminal search dropping below the 10,000-match cap without backfilling earlier history.

## 0.3.14 (2027-01-02)

### Added

- In-app updates on macOS (issue #26): macOS (Apple Silicon and Intel) `.zip` builds now download minisign- and SHA-512-verified releases in-app, check the Bundle ID, and replace the app bundle in place before restarting (falling back to revealing the verified package in Finder when lacking write permission or running under App Translocation).
- Centered update dialog with embedded release notes (issue #26): both the title-bar update badge and Settings → About now open a unified centered dialog displaying Markdown release notes from your current version through the target version (fetched from the website changelog with automatic fallback to the repository changelog), along with a "Skip this version" option.

### Changed

- Updates now download on demand: automatic update checks notify you of a new release without downloading packages in the background; clicking "Download and update" starts the download, which can be minimized to continue in the background.
- Redesigned the title-bar update indicator as a compact semantic pill (collapsing to a circular icon button in narrow windows to prevent accidental restarts) and added a subtle divider between the toolbar and right-side controls.
- Replaced the discontinued Gemini CLI with Antigravity across AI & automation integrations (shared Skill directory detection, stdio/HTTP MCP configuration snippets, and approval client recognition).
- Polished Japanese and Korean UI translations: standardized Japanese terminology (such as `バスティオンホスト`, `タグのない未使用イメージ`, and local-proxy sharing phrasing), and rewrote 120+ Korean strings to replace clunky `을(를)` / `은(는)` / `이(가)` particle fallbacks and unify passphrase wording.

### Fixed

- Fixed shell auto-detection in Windows PowerShell terminals where leading `Ctrl+U` in the POSIX probe was inserted literally by PSReadLine, causing multiple slow module auto-discovery scans and occasional false "terminal busy" errors; also switched PowerShell draft-line clearing to `Ctrl+Home` + `Ctrl+End` so ConPTY no longer coalesces `ESC + Space` into `Alt+Space`.

## 0.3.13 (2027-01-01)

### Added

- Per-host "Existing terminal only" access mode under AI & automation (issue #25): after enabling "Allow AI tools and scripts to use this host" on the host's Other page, choose between Default, Use a separate credential, or Existing terminal only. Hosts set to Existing terminal only never open a new SSH connection—single-host `termlet exec` and MCP `run_command` automatically run visibly in an already-open terminal even when `--terminal` / `terminal: true` is omitted, `list_hosts` and `termlet ls` report `terminalOnly: true`, batch runs skip them, and CLI/MCP file transfers are explicitly rejected (ideal for hardware keys like YubiKey or single-session bastions).
- S3-compatible sync now supports an optional temporary-credential session token (`X-Amz-Security-Token`, such as AWS STS or temporary Cloudflare R2 credentials): enter it when needed in the S3 form under Settings → Sync; it is stored encrypted by the vault on this computer and is not synced.

### Changed

- `termlet exec --terminal`, MCP `run_command` (`terminal: true` or "Existing terminal only" hosts), and the Compose bar's "Run & compare" now natively support PowerShell sessions (Windows PowerShell 5.1 and PowerShell 7+, issue #24): shell probing uses prompt/cache/OS hints to avoid noise, uses ConPTY-safe dynamic sentinels and UTF-8 Base64 dot-sourcing in the current session to preserve working directory, environment variables, and elevation, and accurately reports `$LASTEXITCODE`, `$?`, and thrown exception exit codes.
- Refined the visual hierarchy and interaction states across all 12 Settings pages: soft canvas background with rounded grouped cards and horizontal label-and-control rows, consistent switches, compact segmented controls, "This computer only" badges, and input unit suffixes; the left navigation marks unsaved pages with a blue dot, the bottom save bar distinguishes idle and dirty states, page headers offer "Reset this page" when applicable, and Colors & Highlights includes a "User guide" link.
- Also pause terminal status-bar latency probes, host resource sampling, and recording-clock refreshes while the window is unfocused in the background or covered by other windows (a popped-out Host Overview still samples when visible), and skip unnecessary redraws when the visible status-bar readout and sparkline are unchanged and no overview panel is open, further reducing background wakeups and graphics memory spikes (issue #23).
- Updated the bundled Microsoft ConPTY on Windows to `1.25.261218001` (Windows Terminal v1.25.3521.0).

### Fixed

- When confirming "Overwrite" for a mixed batch upload on desktop, overwrite authorization now applies only to the conflicting files listed in the confirmation dialog while the remaining files keep overwrite disabled, preventing newly created remote files from being overwritten during confirmation; retrying a file or directory upload that initially allowed overwrite also no longer skips unpublished files when an older equal-size same-second target exists.
- SCP-mode uploads now use a fresh random temporary filename on every attempt and explicitly reject an existing remote directory target on commit, preventing leftover hard links from modifying archived files or moving temporary files into a directory.
- Usage-statistics check tasks queued right before turning off anonymous usage statistics now abort after disabling instead of sending a request or recreating the local state file.
- Bracketed IPv6 host addresses consistently (such as `[::1]:2222` instead of `::1:2222`) across SSH and proxy connection errors, authentication prompts, the Host Fingerprints page, the Deploy Public Key dialog, and CLI host-key errors.
- Unlocking or resetting the vault while the Settings page is open now automatically reloads the MCP HTTP token state instead of requiring the page to be reopened.

### Security

- Updated Linux dependencies `zbus` to 5.19.3 / 6.12.0 and `zgvariant` to 2.1.0 to address D-Bus service deadlock and untrusted GVariant deserialization advisories (RUSTSEC-2026-0751, RUSTSEC-2026-0752); Windows and macOS are unaffected.

## 0.3.12 (2026-12-31)

### Changed

- Pause terminal status-bar latency and resource polling, recording clock refreshes, SFTP terminal-directory polling, and log viewer follow polling while the window is minimized, hidden, occluded, or on another Space (sampling still runs when a popped-out Host Overview window is visible), and skip redundant redraws when displayed latency milliseconds, polled directory, or transient monitor errors leave the UI unchanged, reducing background wakeups and graphics memory spikes (issue #23); polling resumes automatically when the window becomes visible again.

### Fixed

- On macOS and Linux, clicking "Open data folder", "Open log folder", "Third-party licenses", or "Open Folder" on the Backup page failed to open the folder (macOS showed an error `-50` alert and Linux did nothing; issue #22): these buttons passed a local path as a URL instead of opening it with the system file manager.
- SFTP uploads and downloads now verify the transferred byte length before committing: if a local file changes size during upload or a remote file hits EOF early during download, the transfer fails without replacing the existing target or publishing a truncated file (covering desktop, CLI, MCP, and batch transfers; remote files with unknown size or growing log files during download continue to work).
- Unauthorized SFTP/SCP uploads (`overwrite=false`) no longer silently overwrite a remote file created concurrently or during a reconnect (SFTP uses non-replacing rename without backup-replace, SCP commits atomically via hard link, and lookup errors such as permission denied or disconnects are preserved instead of treated as missing); clicking "Overwrite" after a conflict now always replaces equal-size same-second targets while keeping normal directory-resume skipping intact.

## 0.3.11 (2026-12-29)

### Added

- Each crash record not yet sent can be sent on its own with "Send" in "Crash records…", without turning on "Send crash reports automatically": only that record's scrubbed summary goes out (no memory dump), and it is then marked "Sent", or "Rejected by the server" if refused; if it can't be sent right now you are told so and the record stays as it was, so you can try again later. The button only appears when there is a receiving address.
- The SFTP file lists can be sorted by name, size, modified time or permissions by clicking the column header; click again to switch between ascending and descending (the first click on size or modified time puts the largest or newest on top). Folders always stay first, the remote and local panes each remember their own order, and the default is still by name.
- Hosts can have a separate sudo password (issue #20): tick "Set a separate sudo password" on the General page of the host dialog and enter it, and it's used at sudo password prompts in the terminal and when opening SFTP as root, so hosts that log in with a private key or SSH Agent can use sudo password filling too; without one, the saved login password is used as before. Like other passwords it's kept in the vault and goes along with sync, backups and exports that include secrets, and Duplicate copies it; the command-line tool never reads it.

### Changed

- Automatic reconnection after a disconnect now lasts at most 5 minutes from the disconnect (the 5 minutes start over when the computer wakes from sleep), then stops and says so; while waiting to reconnect or reconnecting, the notice at the bottom of the terminal offers "Stop reconnecting" to give up without closing the tab, and you can still connect again by hand later.

### Fixed

- On macOS 27, the operating system's major version (`osVersion`) in the anonymous usage statistics was recorded as `28`: it used to be worked out from the kernel version, and is now read from the system's own version number.

### Security

- On Linux, updated `zbus` to 5.19.2 to fix an issue where an unknown D-Bus message header field could disconnect the program from the bus (RUSTSEC-2026-0724); Windows and macOS are not affected.

### Usage statistics

- The daily anonymous usage statistics gain two items: how Termlet was installed (`install`: `installer`, `portable`, `app`, `deb`, `rpm`, `appimage` or `tar`, left out when it can't be told) and whether Termlet on this computer crashed since the last message (`crashed`: yes or no only, nothing from the crash records, used to work out the share of computers without crashes). Each crash record counts once, a crash after that day's message counts toward the next one, and only records left by the version now running count (the receiving server counts this item together with the version, such as "one more computer on 0.3.11 without crashes today", to work out the share without crashes per version; the install method is counted on its own); only records left while usage statistics are on count, so such crash record files carry one extra mark, `statsPending`, which is removed once a message is sent or when usage statistics are turned off. "View what is sent…" still shows the exact message.

## 0.3.10 (2026-12-19)

### Added

- An Intel build for macOS (issue #16): `termlet-<version>-mac-x64.zip`, for macOS 11 or later like the Apple silicon build; it reads its own version file `latest-mac-x64.yml` to tell you about new versions.
- Multi-selection and batch actions in the sidebar host list (issue #14): Ctrl-click (⌘-click on macOS) hosts to add or remove them, or Shift-click to select a contiguous range in the displayed order (across expanded groups, skipping hosts in collapsed groups; applies to hosts only, not groups, workspaces or local terminals), and clear the selection with a plain click, arrow keys, Esc or clicking empty space. Dragging any selected host moves all selected hosts together into a group, to the top level or before/after another host while keeping their order; right-clicking a selected host opens a short menu with "Move to group…", "Export…" and "Delete N hosts…" (Delete, or ⌘⌫ on macOS, also opens the batch delete confirmation listing the first few host names and noting that saved credentials and port forwarding rules are deleted too).

### Changed

- The arm64 versions for Windows and Linux are no longer marked experimental.

### Fixed

- Some old devices could not be reached even with legacy algorithms turned on, failing with "Key exchange init failed", because they only offer a 2048-bit Diffie-Hellman group exchange. They can now connect. With the option off, at least 3072 bits are still required.
- On macOS, centered messages in the terminal area such as "Connecting to …" could break over several lines even with a short host name (issue #17). They now stay on one line when it fits.

## 0.3.9 (2026-12-13)

### Changed

- SFTP opened from a terminal remembers where it was docked and how big it was (issue #13): after you drag the SFTP tab to one side of the terminal (right, below and so on) and adjust the divider, opening SFTP from a terminal puts it on that side at the same size; drag it back into the terminal's tab group and it opens as a tab again. Remembered on this computer, with no new setting; SFTP opened from the host list still opens as a tab.
- HTTPS connections for cloud sync, updates and remote config, crash reports and usage statistics now verify server certificates through the operating system's own verifier on Windows and macOS (brought in by updating the HTTP library to reqwest 0.13, using `rustls-platform-verifier`; Linux still verifies against the system root store), improving compatibility with corporate root CAs and system trust policies. Certificate verification for SSH and Telnet connections through an HTTPS proxy is unchanged.

### Security

- Fixed a timing side-channel issue in RSA private-key signatures when logging in with a locally stored RSA key (Marvin attack, CVE-2023-49092 / RUSTSEC-2023-0071), brought in by updating the SSH libraries (russh 0.66.1, ssh-key 0.7.0-rc.13, rsa 0.10.0). Previously this only affected signing with RSA private keys saved in Termlet; logging in through SSH Agent or Pageant and using Ed25519 or ECDSA keys were unaffected. The default bcrypt round count when exporting a passphrase-protected OpenSSH private key also rises from 16 to 32 upstream, matching current `ssh-keygen`.

## 0.3.8 (2026-12-06)

### Added

- Take the terminal to a folder in SFTP (issue #10): right-click a folder in the remote pane and choose "Go to This Folder in the Terminal" (on empty space it's the current folder, and it's in the command palette while SFTP has focus). It sends a `cd` command to a terminal on this host and switches to it: the terminal SFTP follows, or else the most recently used terminal on the same host in this window; if there's none, you're asked to open one first. With shell integration, the command runs right away only while the terminal is at a command prompt; while a command, a full-screen program or a file transfer is running, or with something already typed on the command line, nothing is sent and you're told why. Without shell integration, the command is only typed in, not run; check it and press Enter. Spaces, quotes, `$` and the like in folder names go through as they are, in POSIX shell single quotes. The item isn't there when the server runs Windows.

### Changed

- Buttons on the snippet bar can be dragged to reorder them (issue #5). This changes the order on the Snippets page in the sidebar, which sync carries to your other computers; as there, dropping one next to a snippet in another group moves it into that group. Release outside the bar or press Esc to cancel; clicking still sends the snippet.
- Confirmation titles in the Chinese interfaces now ask about the action directly (for example “关闭此窗口？”) instead of starting with “确定……”.

### Fixed

- The termlet command and MCP no longer reveal hosts that aren't allowed: hosts without "Allow AI tools and scripts to use this host", and Telnet and serial hosts, are now the same as hosts that don't exist. Using one by name or ID (`exec`, `upload`, `download`, `--terminal` and every MCP tool) reports host not found (`host_not_found`, exit code 2), so callers can't tell whether it exists. Before, it reported `host_not_allowed` (exit code 3), and `--all`, `-g` and `-t` in batch runs listed their names and IDs as "not run". Batch runs pick only from the hosts `termlet ls` lists: naming any other host with `-H` or `-x` reports host not found, and a group with only such hosts counts as not found too; with several hosts of the same name, only the allowed ones count. The audit log still records which host it was, with the error code `host_not_allowed`. Incompatible: scripts that check for exit code 3 need to check for 2 instead.
- Emoji in the terminal (🐮📣😀👍 and so on) now show in color on Windows instead of black and white (issue #9). Symbols that show as text by default, such as ✔ ★ ☀, still show as text, and on every system those followed by the variation selector U+FE0F (such as ❤️) show in color. Emoji take up the same cells as before; those that take up one cell (such as ❤️) are scaled down to fit it.
- Pressing Esc now cancels a drag: hosts, groups and snippets in the sidebar, keyword highlighting rules, tabs (also while dragged outside the window) and files in SFTP. Before, Esc didn't cancel it and went to whatever had focus, such as the terminal.
- Termlet no longer crashes when closing a window on a Mac with a Touch Bar (reported in PR #11). The fix comes from upstream, with an update of the UI library.
- On macOS, the caller in the audit log and in the approval dialog is no longer empty: the command-line tool and MCP calls through it record the chain of calling processes (the shell, the terminal app and so on), as on Windows and Linux. MCP clients connecting over HTTP still get no process chain on macOS.
- ECDSA private keys exported by the ssh-keygen that comes with macOS (`-m PKCS8`) can be imported now; before, they were rejected with "unsupported elliptic curve". ECDSA keys that give the curve as full parameters instead of a curve name (PKCS#8 and SEC1) are read; only P-256, P-384 and P-521 are supported, as before.

## 0.3.7 (2026-11-30)

### Added

- Keyword highlighting can add a background color, and rules can have names. Text colors and backgrounds come from the same list, and the text color can be "Unchanged" to add only a background (for example a light yellow background behind WARN). With a background, the text switches to a readable color, and selections, search results and the cursor are drawn over highlights. Text the program has put on its own background color is no longer recolored by keyword highlighting (before, only its text color was checked). 0.3.6 and earlier show rules with an "Unchanged" text color in red, and 0.3.2 and earlier also drop the names and backgrounds when syncing.

### Changed

- Settings pages show what matters first: page and section titles are a size larger than the items under them, and sections are spaced further apart. A section that expands is the same size as a section title and the whole row is clickable; a part of a section that expands (such as the built-in rules) is the size of an item and shows what's inside while collapsed (such as "15 of 15 on"). States are shown as a dot and a short phrase in a fixed place (such as whether MCP's HTTP access is listening, or "Takes effect after you save"). "Enable app lock…" is no longer a black primary button, which is now kept for Save; "Turned off by the environment variable DO_NOT_TRACK" and "Sending is paused by the publisher" are states and no longer shown in the warning color.
- Settings → AI & automation is rearranged around what you do there. At the top are "Allow access from AI tools and scripts" (showing how many hosts are allowed while it's on, and telling you to allow one when editing a host if there are none), its sub-option "Also works when Termlet isn't open" (unavailable while access isn't allowed) and the audit log. "Connect AI tools" (formerly "Ways to connect") is collapsed by default, shows where the Skill is installed and whether HTTP is listening at the end of its row, and expands the first time you allow access. Inside, Agent Skill, MCP server and the termlet command are shown one at a time, each with a line on who it's for. For MCP you pick the AI tool first and then the transport, and the HTTP settings come before the snippets. Descriptions are cut to one line, with the details moved to the user guide, which "User guide ↗" next to the page title opens at the right chapter; the choices for a rule match are now "Ask me / Block it".
- Settings → General is split into Appearance, Windows and tabs, and Startup and other apps; the interface size and editor dropdowns are narrower, and the editors found on this computer are shown next to the dropdown. The expandable sections under Terminal show what's inside at the end of their rows while collapsed (such as "Status bar: compact" or "No automatic logs", with a reminder while input recording is on), "Clear all command history…" moves to the end of its section, and the font size and scrollback boxes are narrower; the expandable sections under Connection and General show their state too. Descriptions on the Terminal, General, Sync and Privacy & Diagnostics pages are cut to one line, with the details moved to the user guide, which "User guide ↗" next to the page title opens at the matching chapter; "Log detail" now has its label above, like other settings.
- Descriptions on the Security, Connection, Backup, Local Terminals, Shortcuts, About and Colors & Highlighting pages are cut to one line, with the details moved to the user guide; every page except Colors & Highlighting now has "User guide ↗" next to its title. The app lock and scheduled backups show whether they're on at the end of their rows, with "Lock now" there once the app lock is on, and the host key list gets a "Recorded host keys" heading. The keepalive interval shows its unit inside the box, the "ssh-agent, X11 and local proxy" section says once at the top that it applies to this computer only, and the number of confirmed proxy commands is shown as a state; "Add Local Terminal" moves to the end of the list's title row, and "Daily snapshots to keep" now has its label above. The descriptions that appear after choosing WebDAV, S3 or Gist under Sync are cut down too.
- Dialog buttons follow one layout: Cancel on the left, the confirming button at the far right, each as wide as its label instead of two buttons splitting the row in half (new group, port forward, credential profile, connection prompts and others). Cancel and Close always have a border (they had none when generating, importing or exporting private keys and in a few other dialogs), and alternatives such as "Try anyway", "Run with su instead" and "Open with another encoding" sit on the left. New hosts, groups, snippets, port forwards and credential profiles are confirmed with "Create" and edits with "Save", adding a local terminal with "Add", and "OK" when changing permissions now reads "Apply"; Close in the local proxy dialog is no longer filled black while sharing.
- Buttons such as Save and Import are no longer grayed out while a dialog isn't filled in; clicking them says what's missing above the buttons (new snippet, importing a private key, attaching a certificate, trusting a host CA, exporting a private key, changing permissions, choosing hosts, renaming). Button labels say what they do: "OK" now reads "Done", "Rename", "Create" or "Overwrite", Save when renaming a snippet group or a workspace now reads "Rename", and Close in windows that only show something or have finished (public key, usage statistics, crash records, after an export, and so on) is no longer filled black. When closing Settings, "Discard changes" moves to the left in red and Cancel sits next to Save; moving files to the Recycle Bin, which can be undone, no longer uses a red button.
- The host dialog goes from 6 pages to 4: General, Connection, Terminal and Other (Telnet also has 4, serial ports 3). Filling in verification codes automatically moves under the authentication on the General page, AI & automation becomes the last section of Other, and Group sits next to Name, so the fields you usually change for a new host fit without scrolling; the two encodings on the Terminal page share a row. Choosing Private key no longer shows a second row of options but a single Private key dropdown, with keys from the key library at the top and "Key file" and "Paste key" below; credential profiles and the separate credentials for AI tools work the same way. Descriptions are cut to one line, with the details in the user guide.
- Keyword highlighting rules in Settings are now a list: each row has a checkbox to turn it on or off, a style sample (as it looks in the terminal), the name and the pattern, and clicking a row opens an editor for the keyword or regular expression, case matching and colors. Drag rows, or use Move up and Move down under "⋯", to change the order (higher rules win where they overlap); "⋯" also has Duplicate. Point at a row and the preview shows only where that rule matches.
- Importing snippets keeps the order of the groups in the file: new groups follow the existing ones in the file's order, and existing groups stay where they are (new groups used to be sorted in by name).

### Fixed

- The warning that the scheduled backup password can't be opened, the note on the first sync about hosts that match ones at the sync location, and long errors in the port forward dialog now wrap instead of running off the right edge on one line.
- The page list on the left of Settings and the host dialog no longer gets a dark frame around it after you click it; the frame only shows when you move through it with the keyboard.
- In Settings → Terminal, the "Make command history more accurate (optional)" toggle is aligned to the left like the other items instead of centered.
- In Settings → AI & automation, the rows of MCP's HTTP access line up with "AI tool" and the rows below, without the extra indent and the line on the left.

## 0.3.6 (2026-11-28)

### Added

- The portable version can remember its master password on this computer (issue #3): check "Remember on this computer" (unchecked by default) where you enter the master password, then unlock. A copy of the master key goes into this computer's Credential Manager (the master key, not the master password), and you aren't asked again when you open Termlet on this computer. On other computers you still enter the master password; several portable copies on one computer are told apart by their own data and don't affect each other, and it keeps working after you move the folder or change the master password. To stop, click "Forget" under Settings → Security and you're asked again next time. Resetting the vault removes it, and a remembered key that no longer matches the data (for example, the vault was reset elsewhere) is removed automatically and you're asked as usual. It stays on this computer and isn't synced or backed up; it isn't offered when no system keychain is available. The installed version and portable copies set to "This computer only" are unchanged.
- Detected local terminals can be edited and hidden (issue #7): under Settings → Local Terminals, the edit button on a row changes its name, arguments, starting folder and environment variables, and "Restore defaults" puts back what was detected. You no longer need to add a second terminal just to set a starting folder, so the menu doesn't get a duplicate. Ones you don't use can be hidden from the menu next to "+", This Computer in the sidebar and the choices for the default (except the one opened by default); WSL distributions can be hidden too. Changes stay on this computer and aren't synced; they're kept if the shell is uninstalled and apply again once it's back.
- Start in a given folder with the default local terminal (issue #6): `Termlet.exe -openfolder "D:\work"`, written the same way as for MobaXterm (`--open-folder` works too), on macOS and Linux as well. If Termlet is already running, the tab opens in the current window; a folder that doesn't exist is reported and nothing opens; if "Open at startup" is set to the default local terminal, it opens in that folder instead of a second one. On Windows, Settings → Local Terminals can add "Open Termlet here" to the File Explorer context menu (off by default; it only writes the current user's registry and is removed when you turn it off; on Windows 11 it's under "Show more options"). After you move the portable version, it follows the next time Termlet starts, and uninstalling the installed version removes it.

### Changed

- Hovering over a terminal or SFTP tab now shows what it's connected to, on a line of its own: `user@address` for SSH (with the port when it isn't 22), `address:port` for Telnet, the port and baud rate for a serial port (such as `COM3 · 115200`) and the distribution for WSL; SFTP opened as root has root after it. Horizontal tabs, the vertical tab list and its collapsed icons all show it, a title set by the program still appears, and local terminals don't get this line. Before, horizontal tabs only had a tooltip when the program had set a title.
- Lists, dropdowns, the settings pages and other areas whose content doesn't fit now always show a scrollbar, so you can tell at a glance there's more (such as the "Source" dropdown when importing hosts). Before, scrollbars followed the system setting and on Windows 11 only appeared while scrolling by default. The terminal's scrollbar is unchanged.
- The result of "Test connection" in the host dialog is no longer cut off: a long error (such as a proxy command's error output, or the two fingerprint lines at the end when a host key doesn't match) scrolls within its box, and a failure can be copied with the button next to it. Before, only about three lines showed and the rest couldn't be seen.
- When you test a new host that has no name yet, prompts such as the password and proxy-command confirmations name it by its address instead of showing an empty name (such as `Run the proxy command for "" on this computer?`); `%n` in a proxy command is the address too, as it is once the host is saved.
- The snippet bar scrolls sideways with the mouse wheel when its snippets don't fit, so the later ones can be clicked. Before, the wheel did nothing and the last button was cut in half.
- In SFTP, hovering over a truncated file name shows the full name (files that differ only at the end looked the same once truncated), and the path box shows the end of the path, so you can see which folder you're in; it scrolls back to the end after you click in and leave. Before, it showed the beginning and a deep path hid the current folder.
- Areas that could scroll but had no scrollbar now have one: the Tunnels, Keys, Profiles and Snippets lists in the sidebar, the pages of the host dialog, exporting, importing and editing color schemes, the host list when deploying a public key, the snippet picker, batch output, crash reports, host tool details, the collapsed vertical tab bar, and the page navigation on the left of Settings and the host dialog (narrow places get a thin scrollbar that doesn't cover the icons). Lists inside a dialog still scroll when the dialog is taller than the window, and exporting color schemes, deploying a public key, the snippet picker, the command palette and the color scheme picker shrink to fit the window. Buttons at the right end of lists and tables (such as closing a tab in the vertical tab bar, canceling an SFTP transfer or the process of a network connection) and right-aligned figures (CPU in the process table, exit codes in the audit log) make room for the scrollbar, so the thumb no longer covers them or catches their clicks.
- In a short window or at a larger interface size, long menus (terminal tabs, the terminal area, SFTP files, rows in the host tools, hosts and groups in the sidebar, and the local terminals and "More" menus in the title bar) shrink to fit the window and scroll, and dropdown lists stay inside the window too. Before, the last items ran off the bottom of the window and couldn't be clicked.
- Tabs with long names in the top tab bar cut the name short, with the full name on hover. When the tabs don't fit, the current tab stays in view after the window, the sidebar or a split gets narrower, and the end where more tabs are hidden fades out. Before, a host with a long name could take up most of the tab bar, narrowing the window pushed the current tab out of view, and nothing showed that there were more tabs on either side.
- Snippets can be reordered by dragging (issue #5): on the Snippets page in the sidebar, drag snippets to change their order, or into another group to move them there; drag group headings to reorder groups (Ungrouped always comes first). The snippet bar, the picker (Ctrl+Shift+Space) and exports follow this order, and sync carries it to your other computers. Nothing changes until you drag: groups stay sorted by name and snippets in the order they were added.
- Snippet groups can be renamed and deleted as a whole (issue #5): right-click a group heading or click the ⋯ that appears on hover. Renaming a group to the name of an existing one merges them and tells you so; when deleting, choose whether its snippets move to Ungrouped or are deleted too, with the number of snippets shown. When editing a snippet, you can pick an existing group from the dropdown next to the group box instead of typing a name.
- Hovering over truncated text shows all of it: names, addresses and groups in the import preview, the names, routes and target connection errors of tunnels in the sidebar, snippet names and groups, host group names, local terminal names, the names and command lines in Settings → Local Terminals, and options in dropdown lists.
- A terminal tab's context menu is down from 20 items to 11: splitting, sync input, moving to another window and saving as a workspace are under "Splits and Windows ›"; copying the IP address, revealing the host in the sidebar, command history, adding a port forward and lending the local proxy are under "Host ›"; session logs and recording are under "Logging and Recording ›" (along with "Open Recording…" to play one back). In an SFTP tab's menu, opening as root and opening in VS Code or Zed are under "Open With ›" (still listed directly when there are fewer than three). Shortcuts and the command palette work as before.

### Fixed

- In the host tools of a WSL terminal, the Docker page no longer shows "Failed to read containers: …/usr/bin/docker: Input/output error" after Docker Desktop has been started and quit; it says Docker is not running, as when Docker Desktop was never started. When docker in WSL comes from Docker Desktop (not started, started and quit, or WSL integration not turned on for the distribution), the next step is to start Docker Desktop on Windows and turn on WSL integration for the distribution, instead of `sudo systemctl start docker`, which doesn't apply.
- Long dialog titles (such as the proxy command confirmation for a host with a long name) no longer wrap under the close button in the top right.
- When a dialog pops up on its own (such as a question while connecting, or the confirmation when closing the window), a tooltip that was already showing (for a tab, a host, truncated text and so on) goes away instead of staying on top of the dialog; tooltips inside the dialog work as usual.

## 0.3.5 (2026-11-26)

### Added

- The SFTP local side can open WSL: the "Places and Drives" menu (the drive icon) lists your WSL distributions after the drives (the same ones as the menu next to "+" in the title bar, without Docker Desktop's internal distributions; three or more go into a "WSL Distributions" submenu). Choose one to open the default user's home folder in it and upload or download between WSL and the server directly, without installing sftp-server in the distribution. A distribution that isn't running is started only when you choose it, which can take a few seconds. In WSL, names starting with `.` count as hidden; Linux permissions, symbolic links and file names Windows doesn't allow can't be kept when going through Windows, so use the WSL file manager when you need them.
- Computers on the LAN can transfer files over MCP too: the AI over there calls `upload_file` or `download_file` with just the host and the path on the server, Termlet checks it and gives a one-time transfer link, and the AI sends or fetches the file with curl on its computer (`curl -T` to upload, `curl -o` to download). The file goes between that computer and the server through Termlet (over SFTP, or SCP when the server has no SFTP), never through the AI's conversation and with no size limit, and files on this computer stay out of reach. A link works once, for 10 minutes, and only from the computer that asked for it; host access and the audit log work as usual (source "MCP·LAN"), and an upload cut off halfway deletes its temporary file on the server, leaving the file there as it was. Before, computers on the LAN could only list hosts and run commands.
- Snippets can be exported: choose "Export Snippets…" under More on the Snippets page (where the "Import Snippets" button has moved too) or in the command palette, select groups (all by default; ungrouped snippets can be selected too) and save a JSON file (`termlet-snippets-date.json` by default) with each snippet's name, content, group and whether it runs after sending. The file is plain text, so passwords and anything else written in your snippets are saved as they are. On another computer, import it with "Import Snippets…" and the source "Termlet snippets (.json)", next to NyaTerm's; picking the wrong one still works, as the file is recognized by its contents. You get a preview as before, snippets with the same name and content as existing ones are marked "Exists" and not imported again, and parameters such as `{{name:default}}` and `{{.Names}}` stay as written. Before, only snippets exported from NyaTerm could be imported.

### Changed

- When opening SFTP, if the local side was last in a WSL folder and that distribution isn't running, it no longer goes back there (which used to start the distribution) and opens your downloads or home folder instead.
- When you use `termlet.exe` (the command-line tool on Windows) in WSL, local paths can be written the WSL way: in uploads, downloads, `--script`, `--input`, `--output-dir`, `-H @file`, `skill install --dir` and `local_path` in MCP, `/mnt/c/…` becomes `C:\…`, and `/home/…` and the like become `\\wsl.localhost\<distro>\…` when the current directory is inside WSL. An absolute path inside WSL given while the current directory is under `/mnt/…` is now a usage error that says how to write it, instead of being taken as a path on the current drive (`C:\home\…`, where batch downloads and `skill install --dir` used to quietly create folders and write). On Windows, all local paths starting with `/` follow these rules; `/tmp/x` used to mean `C:\tmp\x` on the current drive. The Agent Skill now explains how to use it in WSL, and the user guide has a new "In WSL" section.
- Batch run is easier to find: "Batch Run…" in the command palette also turns up for "multi", "compare", "batch", "run on hosts" and similar words, in any of the five interface languages whatever language the interface is set to; and the toolbar can have a Batch run button (hidden by default; tick it in the Toolbar section of Settings → General, or with "Customize Toolbar…" on a title bar button's right-click menu), which works like the command palette entry and starts by choosing hosts. "Batch Run…" is gone from the group context menu: tick the group in "Choose Hosts" instead, which picks the hosts in it, subgroups included.

### Fixed

- On Windows, when Termlet wasn't running and the `termlet` command or the MCP server (`termlet mcp`) started it in the background, the calling AI tool or script only got the result once that background Termlet exited (after 10 minutes without requests), so it looked stuck: Termlet had inherited the caller's output pipe. Calls now return as soon as the command finishes, and the background Termlet now runs in its program folder instead of holding on to the folder it was called from (which couldn't be deleted until it exited).

- Deleting on the local side in places without a Recycle Bin (network shares, mapped network drives, WSL, USB sticks and other removable drives) said "Move to Recycle Bin" but deleted the files permanently, with no way to get them back. These places now say "Delete Permanently" in the menu and that the items will be deleted permanently and can't be recovered; everywhere else items still go to the Recycle Bin, and if Windows can't move something there (for example, it's too large), nothing is deleted and you're asked whether to delete permanently, so nothing is deleted permanently without asking.
- Uploading a named pipe, device file or other special file no longer hangs: it's skipped and you're told such files can't be transferred (inside folders they're skipped as before). Such files in WSL look like regular files through Windows; the local side now recognizes them too, where it used to report a system error after about 20 seconds.

## 0.3.4 (2026-11-25)

### Added

- Batch run tab: run the same command on a set of hosts or open terminals and see the results merged. Open it with "Batch Run…" in a group's context menu (targets the hosts in the group, subgroups included) or in the command palette. With the Hosts target it runs over new connections without opening terminals (with the same credentials as a terminal; hosts don't need to be allowed for AI tools and scripts). "Choose Hosts" picks them by group, tag or search; Telnet and serial hosts can't be picked. Hosts whose fingerprint isn't confirmed yet, or that need a password or verification code typed in, are listed as unreachable, with "Open in Terminal" in the results. With the Open terminals target it runs in the terminals (needs bash / sh), with their current directory and environment, which is the way to reach hosts behind a bastion. The command can span several lines and you can insert snippets (filling in their parameters first); Ctrl+Enter (⌘↩ on macOS) runs it, and ↑ ↓ recall the commands run in that tab. Each target gets the same status words as the command-line tool (succeeded, failed, unreachable, timed out, canceled, not run), identical outputs are merged into one group, other groups show only the lines that differ from the first, and unsuccessful targets are listed with the reason; you can stop, retry the unsuccessful ones and copy the results. Terminals stay usable while it runs and the tab can move to another window; closing the tab or window while it runs asks first. The command is checked against the dangerous command rules once, and the confirmation says how many targets; the audit log gets an entry per target with the source Batch run and one batch ID per run.
- Batch runs in the command-line tool: give `termlet exec`, `upload` or `download` options that pick hosts instead of `<host>`, and the same command runs (or the same file is transferred) on a set of hosts at once, each over a new connection, with no terminals to open first. Pick hosts by group (`-g`, subgroups included; groups with the same name can be written as paths such as `prod/web`), tag (`-t`, which must also match the group), a list (`-H a,b`, or `-H @file` to read it from a file) or all of them (`--all`); `-x` excludes hosts, and `--list` only lists the hosts that would run or be skipped. Only SSH hosts allowed for AI tools and scripts are used, and the rest are listed as "not run" with the reason. Up to 10 run at a time (`-j` changes it, up to 64), `--timeout` limits each host's command (SIGTERM when exceeded), and `--max-fail` stops starting new hosts after that many failures. A progress line appears as each host finishes; at the end, hosts with the same exit code and output are grouped together (`--no-group` prints them one by one), the hosts that didn't succeed are listed with the reason, and a summary line counts failed commands and unreachable hosts separately. When piped, the output is JSON (`--json-lines` gives a line per host), and `--output-dir` writes an output file per host plus `summary.json` and `retry.txt` (`-H @retry.txt` reruns just the hosts that didn't succeed). While it runs, Ctrl+C lists the hosts that haven't finished, and pressing it again cancels them all. A dangerous command asks for approval once for the whole batch, and the dialog shows how many hosts and which; the audit log gets one entry per host, all with the same batch ID, and "Same batch" in the details filters to it. The new exit code 8 means some hosts didn't succeed. A batch download puts each host's file in a subdirectory named after the host. The protocol between the command-line tool and Termlet is now version 2: an older Termlet doesn't support batch runs, and the command-line tool asks you to update it.
- `termlet exec` gets `--script <file> [-- args…]`, which feeds a local script to the remote shell over stdin (the `#!` line picks bash, sh and so on), with arguments and without leaving the script on the server; it's checked against the dangerous command rules too. `--input <file>` sends a local file to the remote command's stdin (for example `--input nginx.conf "sudo tee /etc/nginx/nginx.conf"`). Both work for one host or a batch.
- Settings can be searched: the search box above the categories (Ctrl+F, ⌘F on macOS) filters by page name and by the titles and descriptions of settings, lists only the pages with matches along with how many, and highlights the matching settings, expanding collapsed sections, switching tabs and scrolling to the first match. Text in all five interface languages matches, so typing "字体" finds Font even with the English interface; with several words separated by spaces each one has to match, and Esc clears the box. The Shortcuts page has its own search box that filters by action name or key (such as ctrl+shift+c) and expands the fixed shortcuts when a row there matches; a search in Settings that finds shortcuts carries over to it.
- New MCP tool `run_command_on_hosts`: an AI tool can run the same command on a set of hosts at once (picked by host, group or tag, with an optional time limit per host), and hosts with the same output come back merged, so dozens of hosts that agree take the space of one. Checks, approval and auditing work as for `run_command`, and computers on the local network can use it too.
- Programs in the terminal can copy text to this computer's clipboard (OSC 52): when pi, tmux, Neovim and the like copy on a server, the text lands in your local clipboard. Before, pi showed "Copied!" but the clipboard did not change. Writes are accepted only while the Termlet window is in front and that terminal has focus, and each one shows a notice in the top right, such as "web-1 copied N characters to the clipboard", with "View" to see what was written. Programs cannot read your clipboard (read requests get no answer), and at most 1 MB is accepted at a time; anything larger is not written and you are told why. It is on by default and can be turned off with "Let programs write to the clipboard" under Settings → Terminal → Behavior. Session replays never write the clipboard.
- Ctrl+C copies when text is selected (as in Windows Terminal) and then clears the selection; with nothing selected it still goes to the program as an interrupt. Ctrl+Shift+C and Ctrl+Insert work as before; on macOS copying stays ⌘C and Ctrl+C always goes to the program.
- The SFTP remote and local panes can filter the current folder by name: in the list press Ctrl+F (⌘F on macOS) or /, or click the magnifier at the right end of the Name column, and a filter box opens under the header. Only items whose names contain the text are shown (ignoring case); with `*` or `?` the text is a wildcard pattern for the whole name (such as `*.log`), and the box shows how many items are shown out of how many. The first match becomes the current row: Enter or ↓ returns to the list, and Enter again opens it. Select all, Shift selection, dragging, downloading and deleting only act on the items shown. Esc clears and closes the filter; changing folders clears it, while refreshing and uploading keep it. When the remote pane follows a terminal, the box has "Find in terminal", which puts a `find` command that searches the current folder and every folder under it by name into that terminal and switches to it (without running it, after anything already typed on the command line); press Enter to run it.

### Changed

- Settings now open as a tab in the main window instead of a pop-up dialog (issue #3): next to the terminal tabs, filling the tab area and growing with the window, so you can drag it beside a terminal or move it to another window. Each window has at most one; opening Settings again from the gear, the command palette or a menu switches to it and shows the page you asked for. Changes are still written only when you click "Save", and Settings stay open afterwards while the terminal next to them picks up the new font, cursor and colors, so you can keep adjusting; "Discard changes" goes back to what was last saved. With unsaved changes the tab name starts with "●", closing the tab asks whether to save, discard or cancel, and closing the window or quitting includes them in its confirmation (closing the window used to drop changes in an open Settings dialog); a tab with unsaved changes can't move to another window. Ctrl+S (⌘S on macOS) saves; Enter in a text field no longer saves the whole page, and Esc no longer closes Settings. If settings change elsewhere while the tab is open (switching light / dark from the title bar, zooming from the command palette, cloud sync, another window), the tab follows along when you have no unsaved changes, and saving writes only what you changed, so it never puts the other change back. Passwords half-typed in Settings are cleared when Termlet locks. When the tab is narrow the categories on the left show only icons.
- Settings now have 12 pages instead of 14: Toolbar moved into General (as a section, collapsed by default), Color Schemes and Highlighting became Colors & Highlighting (two tabs), Host Keys moved into Security, and the privacy, diagnostics and log detail parts of About became Privacy & Diagnostics (About keeps the version, links, data folder and updates). Long pages are split into sections with the rarely used ones collapsed: Terminal has Appearance and Behavior, with Status bar and notifications, File transfers, Session logs and recording, and Command history and suggestions collapsed; on Connection, the ssh-agent address, X display and the local proxy lent to servers sit in one section; on AI & automation, the ways to connect (the termlet command, Agent Skill, MCP) and the 15 built-in rules are collapsed, the rules into one line that says how many are on; on Shortcuts, the fixed shortcuts are collapsed. "Customize Toolbar…" on a title bar button's context menu, the Keyword highlighting button in the toolbar and "Customize Toolbar…" and "Keyword Highlighting…" in the command palette still go straight there (opening that section or switching to that tab).
- Calls in the audit log that couldn't run (unreachable, host not allowed and so on) now show the result Error instead of Failed, so they aren't confused with batch-run failures, which mean a non-zero exit code. The Source filter has a new "Batch run" (runs in the Batch run tab).
- The compose bar's "Run and Compare" now shows its results in a Batch run tab (no more dialog, so the window stays usable while it waits) and is recorded in the audit log; running again in the same window reuses that tab unless it's still running.
- While sync input is on, snippets (from the snippet bar, the picker or the sidebar) go to every synced terminal, matching the banner that says keystrokes go to all of them, and are checked for dangerous commands like typing and pasting. Before, they went only to the current terminal.
- A snippet that would run and matches a dangerous command rule asks for confirmation first; cancel and nothing is sent. Snippets that are only typed, not run, aren't checked. Before, snippets skipped the dangerous command rules (the compose bar and sync input both checked them).
- In SFTP, a new folder or a renamed item is selected once it's created or renamed (if the filter would hide it, the filter is cleared first); before, the selection stayed where it was.
- Removed "Open SFTP on the Right" (from the terminal tab menu, the command palette, the macOS menu bar and the shortcuts): to put SFTP next to a terminal, open it and drag its tab onto one side of the terminal's content to split the pane. The command palette gains "Open SFTP File Manager for This Host", which works like the "SFTP" button in the title bar (a new tab sharing the terminal's connection and following its folder), even when that button is hidden. A shortcut you assigned to it no longer does anything and the key is free for other actions; your other shortcuts are unaffected.
- On Windows, local terminals and WSL now run through the Microsoft ConPTY that ships with Termlet (`conpty.dll` and `OpenConsole.exe` from Windows Terminal 1.25, next to Termlet.exe), which is newer than the one built into Windows: programs that use the mouse, such as vim, htop, tmux, mc and pi, now get clicks, drags and the wheel. Before, dragging only made a Termlet selection and the wheel turned into arrow keys in full-screen programs; hold Shift while dragging to select with Termlet instead. The portable package ships them too. If local terminals fail to open, delete the two files to go back to the built-in ConPTY (see "Local shells" in the user guide).

### Fixed

- In the sync input grid, the compose bar's "Current tab" also sent to terminals marked "Excluded"; it now sends only to the synced terminals.

### Usage statistics

- The feature list (`features`) has one more item, `batch_exec`: ran a batch (`exec -g` and the like on the command line, `run_command_on_hosts` over MCP, the Batch run tab including the compose bar's "Run and Compare"), 51 items in all.

### Security

- On Windows, Termlet now limits where DLLs loaded by name are searched to its own folder and System32 at startup: before, a DLL with the same name (such as `conpty.dll`) placed in the current folder or on PATH could be loaded (DLL planting).

## 0.3.3 (2026-11-22)

### Added

- The MCP server can now be reached over HTTP: under Settings → AI & automation, set the MCP server's transport to "HTTP" and turn on listening, and Termlet serves MCP on this computer at `127.0.0.1:47800` (the port can be changed); AI tools connect with the address and a token. It's off by default and only accepts connections from this computer (web pages in a browser can't connect); every request needs the token (Termlet checks it against a digest only, and you can regenerate it at any time); and since Termlet itself listens, it only works while Termlet is running. Claude Code, Codex, Cursor, VS Code (GitHub Copilot), Gemini CLI and generic JSON for other tools have configurations that include the token when copied and all go in user-level configuration; Claude Desktop can only use standard input and output. Tools, approval of dangerous commands and the audit log work as with standard input and output; the audit log's Source shows "MCP·HTTP (client name)" and records the process that opened the connection (Windows, Linux), and AI tools on a server can use it through SSH remote forwarding. It can also listen on "This computer and LAN": only connections from private ranges are accepted, with a separate LAN token that can be regenerated on its own; the other computer can only list hosts and run commands (it can't upload or download files on this computer), and the audit log and approval dialog show its address. Traffic on the LAN is unencrypted, so use it only on trusted networks; the settings page and user guide explain the risks, the Windows Firewall prompt, and encrypted alternatives such as SSH forwarding and Tailscale.
- Keyword highlighting: IPv6 addresses are now marked by default (full and `::`-compressed forms, zones such as `fe80::1%eth0`, `/64` prefixes, `::ffff:192.0.2.1`, and bracketed forms with a port such as `[::1]:22`; times, MAC addresses, certificate fingerprints and code such as `std::vector` are not mistaken for IPv6), added on upgrade if you never changed the rules. New "Add Preset": besides the defaults, you can add URLs, MAC addresses, UUIDs, dates and times, and numbers (with their units, such as `230ms` and `1.5GiB`); presets already in the list are checked, they're inserted in a fixed order (URLs first, numbers last) so URLs and dates aren't colored in pieces, a default rule deleted by mistake can be added back, and presets in the list show their name in front of the pattern. Colors can be customized: red, green, yellow, blue, magenta and cyan still take whichever is clearer in the color scheme (they look the same after the update), the new Dark Red and so on always use colors 1–6 of the terminal color scheme and Bright Red and so on colors 9–14, and "Custom Color…" picks any color with a color picker or a typed value, darkened or lightened automatically when it isn't clear enough on the background (contrast below 3:1); the swatches, menu and preview in Settings show the color as it actually appears on the current scheme. When synced to 0.3.2 or earlier, rules with a dark, bright or custom color are shown in red (the rules themselves are kept), and saving the settings in those versions changes their color to red.
- 13 new built-in terminal color schemes, 39 in total: One Dark Pro, Ayu Dark / Light, VS Code Dark 2026 / Light 2026, Monokai (VS Code) (the Monokai theme that ships with VS Code), Tomorrow Night, Catppuccin Frappé / Macchiato, Rosé Pine Moon, Nightfox / Dayfox and Kanagawa Lotus, each taken from the project's own files, with its source and license.
- SFTP online editing supports UTF-16 (LE and BE). Files with a BOM (text redirected with `>` in Windows PowerShell 5.1, .reg files, some Windows logs and exported CSV files) open directly, and files without a BOM are detected too when it's clear. Saving keeps the original encoding, BOM and line endings, and characters such as emoji are saved correctly. The status bar shows the encoding (such as "UTF-16LE BOM"), and "Reopen with another encoding" offers UTF-16LE and UTF-16BE. The encodings for host settings, terminals and SFTP file names are unchanged (UTF-8, GBK / GB18030, Big5).
- Three new sources under Import Hosts. “NyaTerm (local data or .nya backup)” reads the local database (`~/.nyaterm/nyaterm.redb`; quit NyaTerm first) or an encrypted `.nya` backup exported in NyaTerm’s settings (enter the password set when exporting): SSH, Telnet and serial connections come with groups, notes, tags, encodings, X11, commands run after login, jump hosts, proxies (SOCKS5, HTTP, proxy commands), port forwards and quick commands, and NyaTerm “accounts” become credential profiles (an existing profile with the same name and username is reused); attached OpenSSH certificates aren’t imported and agent forwarding is turned off. “ShellRS (data folder or sync folder)” reads the local `shellrs.db` by default (even while ShellRS is running): SSH, Telnet and serial hosts come with groups, notes, jump hosts, HTTP / SOCKS5 proxies, port forwards and commands run after login, command snippets become quick commands, credentials become credential profiles (password, private key or SSH agent), and hosts set to “No password” use ssh-agent. ShellRS keeps passwords in the system keychain, so they aren’t imported from the data folder; if ShellRS syncs, choose its sync folder instead and enter the sync password to import login passwords, proxy passwords, credential passwords, private keys and one-time code secrets too. “NyaTerm quick commands (exported .json)” (issue #2) turns categories into groups (nested ones written as “Parent / Child”), converts variables and escapes from NyaTerm’s rules to Termlet’s, adds a trailing line break to “execute” and line-by-line commands, and doesn’t import snippets identical to existing ones; “Import Snippets…” on the Snippets page and in the command palette opens it with that source chosen. Imported passwords and one-time code secrets go into the vault and private keys into the key library, and port forwards aren’t started automatically; anything that doesn’t map (pauses `\p`, option lists, sending intervals, unrecognized variables, descriptions, colors, icons, pinning and risk levels in quick commands; multi-hop jump chains or custom login prompts in ShellRS) is spelled out in the preview. Importing terminal color schemes also recognizes the `nyaterm-theme.json` exported from NyaTerm’s theme designer (its terminal’s 16 colors plus foreground, background, cursor and selection colors).

### Changed

- MCP server and command-line tool: you now pick the AI tool for the MCP configuration from a drop-down, which adds VS Code (GitHub Copilot, in `~/.copilot/mcp-config.json`), Gemini CLI and generic JSON for other AI tools; Claude Code, Codex and Gemini CLI get both their `mcp add` command and the configuration file, each with its own Copy button. For Claude Desktop, you now find the configuration file through its Settings → Developer → Edit Config (on Windows its location depends on how it was installed, so the path given before wasn't always right). The Codex configuration raises `tool_timeout_sec` from 300 to 900 (the longest a single command may run, including the time you take to approve it, before Codex stops it) and explains how to skip the confirmation Codex itself asks for before every command, upload and download. When a dangerous command comes from MCP, the approval dialog's title names the AI tool (such as "Claude Code (MCP) wants to run a dangerous command on …"; common tools by product name, others by the name they report), and tools without a brand logo get a generic AI icon; before, it always said "The command-line tool". When an AI tool asks for it (a `progressToken` in the request, which Claude Code and Codex both send), the MCP server reports progress every 15 seconds while a command runs, so longer commands are no longer cut off by tools that stop calls showing no progress. Canceled calls (the AI tool stopped partway, or the command-line tool or AI tool quit) show as "Canceled" in the audit log instead of "Failed". When an OpenSSH login certificate (including one used for a jump host) expires in less than an hour, `termlet exec`, `upload` and `download` run as usual and add a line on stderr saying when it expires, about how many minutes are left and which jump host it's for; the JSON gets an `expiringCertificates` field (plus `jump` for a jump host's, left out when no certificate is about to expire), and MCP results warn you the same way. Before, only the terminal warned you, so command-line and AI calls found out only once the certificate had expired and they couldn't connect.
- When a host's name resolves to both IPv6 and IPv4 addresses, both are now tried in parallel (Happy Eyeballs): the address your system prefers goes first, and if it hasn't connected within 250 milliseconds the other kind is tried at the same time; whichever connects first is used. Before, addresses were tried one at a time with up to 15 seconds each, so with broken IPv6 on your computer you waited for it to time out before IPv4 was tried; the connection timeout is now 15 seconds in total. This applies to SSH, Telnet, connecting to proxies, port forwarding and "Lend Local Proxy to the Server" connecting to targets on this computer, and X11 forwarding connecting to your X server, so writing `localhost` for something that listens on IPv4 only no longer costs about 2 seconds on Windows either.
- The local address of local and dynamic forwarding can now be `::` (all IPv6 addresses), with the same warning as 0.0.0.0 that other devices on the network can reach it; 0.0.0.0 listens on IPv4 only and `::` on IPv6 only, so you can add one rule for each on the same port. Before, only loopback addresses and 0.0.0.0 were accepted.
- The "Command-line tool" page in Settings is now called "AI & automation", since it covers more than the termlet command: the Agent Skill, the MCP server, the audit log and the dangerous command rules too. The switch at the top now reads "Allow access from AI tools and scripts". The page of the same name in the host dialog is renamed too, and its options now read "Allow AI tools and scripts to use this host" and "Use a separate credential for AI tools and scripts". Error messages from the termlet command and the Agent Skill use the new name (an installed Agent Skill shows that an update is available).
- When a search in the color scheme library finds nothing, it now suggests importing scheme files from other terminals or reading the schemes in Windows Terminal, Xshell, MobaXterm and Tabby installed on this computer, with a button for each. The import dialog starts reading as soon as you switch to "Installed clients".
- In highlighting regexes, `\B` now uses ASCII word boundaries like `\b` (text right next to Chinese counts as a boundary), which makes matching faster on lines with Chinese text.
- When you double-click a file whose encoding can't be detected (not UTF-8 or UTF-16 text), the prompt now lets you open it in an encoding you choose (GBK / GB18030, Big5, UTF-16LE, UTF-16BE) as well as download it. Before, it could only be downloaded, so GBK and Big5 files couldn't be opened to switch the encoding.
- In online editing, a BOM at the start of a file no longer stays in the editor as an invisible character; it is still written back when you save (UTF-8 files with a BOM too). Before, text typed after Ctrl+Home went in front of the BOM, so the saved file no longer started with it.
- Importing from FinalShell: groups now use the folders’ names (from `folder.json`, nested as in FinalShell) instead of their IDs (the folder names under `conn`), and connections in FinalShell’s recycle bin and RDP and other non-SSH connections are no longer imported as SSH hosts (non-SSH ones count as skipped in the preview). Descriptions, terminal encodings and saved login passwords now come along too: FinalShell’s saved passwords can be recovered without any password, so, as with Electerm and Netcatty, they’re imported only when you tick “Import saved passwords” below the preview (off by default); they go into the vault, and importing again only fills in the ones not saved yet. You can choose FinalShell’s data folder (its install folder), the `conn` folder in it, or a folder exported with right-click in FinalShell, and the default locations now include the install folder recorded in the registry, `%APPDATA%\finalshell`, and the locations on macOS and Linux. Connections with the port written as a string, or without a username, are imported too (the latter with a reminder to fill it in). Private keys, proxies and port forwards that FinalShell keeps itself aren’t imported; the preview notes them for each host.
- A leaner interface: the three encodings in the terminal tab menu are now under a "Server encoding ›" submenu (as in the terminal's context menu); "Lend Local Proxy…" is now "Lend Local Proxy to the Server…"; "Open SFTP Beside the Terminal" and "Open SFTP on the Right (Follow the Terminal's Folder)" are now both "Open SFTP on the Right"; the captions at the top of the sidebar's Keys, Profiles and Tunnels pages are gone, and the tip at the bottom of the Snippets page only shows while there are no snippets; the command palette no longer repeats the same icon and "Command" on every row when it lists only actions; several descriptions in Settings are shorter (icons, taskbar progress, tab position, interface size, resource usage, notifications when commands finish, command suggestions, allowing access from AI tools and scripts), the app lock and master password descriptions explain how the two differ, and the "Check before pasting" description says where the dangerous command rules are set; and key names on the Shortcuts page are written the same way (Esc, Page Up and so on). The start page and the empty host list now offer "Import hosts…". In the host dialog and credential profiles, fields that only had placeholder text (proxy, TOTP secret, key source, key file, certificate, key passphrase and so on) now have labels, and the key file has a "Browse…" button.

### Fixed

- The buttons in the find bar of terminals and replays, in the replay toolbar, the encoding and "proxy" buttons on the terminal's status bar, and the buttons in the file transfer bar: while a drop-down or context menu next to them was open, moving the pointer over them showed their tooltips on top of the menu.
- The "recording" and "root" badges on tabs: if the pointer rested on a badge while its tab's context menu was open, the tooltip didn't show after the menu closed until you moved the pointer off the badge and back.
- With "Right-click in the terminal" set to show a menu, right-clicking the terminal area or a replay showed no menu (right-clicking the tab worked). When a program has turned on mouse reporting, right-clicks still go to the program.
- When you first connected to a host at an IPv6 address on a port other than 22, the title of the fingerprint dialog read "::1:2222", so you couldn't tell which part was the port; it now reads "[::1]:2222".
- Switching pages in the host dialog kept the previous page's scroll position, cutting off the top of the new page; it now goes back to the top.

### Usage statistics

- The daily anonymous usage statistics gain one item: which features were used since the last message (`features`). It contains only names from a fixed list (such as `ssh`, `sftp` and `port_forward`; 50 in all, listed with their meanings under "Usage statistics" in the user guide), with no counts, times or order of use. The message goes out the first time Termlet is used each day, so the list covers what was used since the previous message and is removed from this computer once sent. The server only adds each name to that day's counts; it doesn't keep the list or combine it with the version, country or anything else. A new file, `usage-features.json`, holds only the list not yet sent. With "Send anonymous usage statistics" off, or `DO_NOT_TRACK` or `TERMLET_USAGE_URL=off` set, no list is kept, and turning it off deletes the file; "View what is sent…" still shows the exact message.

### Security

- Updated the url dependency to 2.5.9, which fixes a stack overflow in `Url::origin()` on nested `blob:` URLs (RUSTSEC-2026-0592); Termlet's own code doesn't call it, so the impact is small.

## 0.3.2 (2026-11-19)

### Changed

- The Agent Skill now lists Pi: Pi reads the shared folder `~/.agents/skills`, so Settings → Command-line tool names it and detects it when Pi is installed; from the command line, `termlet skill install --agent pi` works too (same as `--agent agents`).
- When the command-line tool or MCP asks you to approve a dangerous command, the seconds left before it's blocked now count down in the dialog; before, the number was fixed when the dialog opened.
- For commands you approve, the duration now covers only running them, not the time it took you to click "Allow": the time spent waiting for approval is reported separately (`approvalWaitMs` in the JSON from `termlet exec`, "plus … waiting for the user's approval" in MCP results, "Waited … for approval" in the audit log details). Older audit entries are unchanged and their duration includes the wait.
- The audit log's Source now tells MCP apart: calls through the MCP server show as "MCP (client name)" and can be filtered on their own under "All sources"; before, they were mixed in with the command-line tool and you had to open the details to see the caller. Older entries are recognized too. In CSV and JSON exports these entries have the source `mcp`, and the CSV gets an `approval_wait_ms` column at the end.
- "Delete All…" in the crash records now asks first and says this can't be undone.

### Fixed

- After actions in Settings that run right away (importing host CAs from known_hosts, copying the version info, installing the Agent Skill, changing PATH and so on), the pop-up message was hidden behind the Settings dialog, leaving only its end or nothing visible; the result now appears at the bottom of the dialog. Export and copy results in the audit log and crash report dialogs now appear inside those dialogs too.
- In Chinese and Japanese text, when the reason on a failed-connection page wrapped, a closing "。" could end up alone at the start of a line; the explanations shown when host tools are unavailable or need root, and the reasons for failed SFTP transfers, had the same problem.
- Results of "Export Public Key…" and removing a certificate in the public key dialog, and those in the Command History, Lend Local Proxy to the Server, Clean Up Docker, host tools' root permission dialog (copying a command) and "Open remote folder in …" (when writing ~/.ssh/config fails) dialogs and of reading a certificate file in the host and credential profile dialogs, were also hidden behind the dialog; they now appear inside it.
- The icon of a message inside a dialog sat higher than its text.
- The result of exporting diagnostics on Settings → About appeared at the very bottom of the page while the previous "Diagnostics copied" stayed at the bottom of the dialog; it now appears at the bottom of the dialog like other results, replacing the previous one. After deleting crash records, "Crash record copied" no longer stays.
- In Settings, switching from a category scrolled down to another one left the new category scrolled down as well (easy to click the wrong thing); it now starts at the top.
- When you right-clicked a row in the sidebar, a tab, a snippet, the file list and so on after its tooltip had appeared, the tooltip floated over the context menu and covered its first item.
- With no hosts, the sidebar's hint wrapped so that the last character and the full stop sat alone on the second line (in Chinese); its two sentences now take a line each.
- The X11 forwarding hint on a host's Connection page and in the user guide was wrong: VcXsrv comes with xauth, which Termlet looks for in its install folder, so the default "untrusted" mode works with it; only X servers without xauth, such as X410, need "Trusted".

### Security

- Updated the pageant dependency to 0.2.5: with agent forwarding on for a host and Pageant as the local agent (Windows), a malicious or compromised server could send a message claiming a huge size over the forwarding channel and make Termlet use memory until it crashed (denial of service, GHSA-662x-8wvj-2276). Agent forwarding is off by default.
- Updated the russh dependency to 0.65.1, which fixes two low-severity issues (GHSA-9264-jvgf-6w2f, GHSA-736f-c93q-9fwx) in a key-exchange callback and the agent server that Termlet doesn't use; Termlet isn't affected by them.

## 0.3.1 (2026-11-17)

### Changed

- On Windows, "Restart and install" now shows an "Updating Termlet" progress window that closes and reopens Termlet when it's done; before, nothing was visible for those few seconds and it was easy to think nothing had happened. This already applies when updating from 0.3.0.
- Vertical tabs: "Focus tab list" now has a default shortcut, Ctrl+Shift+J (⇧⌘J on macOS); then choose a tab with the arrow keys. If you've already given that combination to another action in Settings, your setting wins.
- The host tools icon at the right end of the terminal's status bar is gone: click the status bar itself, right-click it and choose "Show overview", or press Ctrl+Shift+O (⇧⌘O on macOS) to open the overview as before.
- The host tools panel's sections are easier to tell apart: each Overview section, and the lists and details on the Processes, Services, Docker and Network pages, now sit on their own bordered cards; the process list still shows the User column at the default width.

## 0.3.0 (2026-11-15)

### Added

- **Open source**: Termlet is now open source under [AGPL-3.0-or-later](LICENSE), with the source code at [github.com/termlet/termlet](https://github.com/termlet/termlet); Settings → About has a new Source code link, and the packages include the full license text. Packages are now built and signed by GitHub Actions and come with GitHub build provenance attestations, so `gh attestation verify` can show which build of this repository produced them. See [CONTRIBUTING.en.md](CONTRIBUTING.en.md) to get involved.
- **Host tools**:
  - A new Overview page: system and kernel, uptime, 10-minute charts for CPU (with per-core, iowait and steal), memory and network (hover for readings), each disk with inode usage, and the processes using the most CPU. Clicking the status bar at the bottom of a terminal opens it.
  - The Overview can pop out into a small always-on-top window (one per host, with its position and size remembered per host; it can't stay on top on Linux), which can reconnect by itself after a disconnect.
  - Processes: shows the systemd service and container each process belongs to, and can hide processes inside containers; a tree view and a filter by user; wide panels show the command line and can merge processes with the same name.
  - Services: the details show why a service failed, its exit code, how long it has run, restarts, memory and recent logs; services are grouped into custom and system ones; a new Timers sub-page (showing the server's time zone, with your local time on hover when they differ).
  - Docker: containers show their CPU and memory use, and unhealthy ones get their own filter; selecting a container shows its details (ports can be forwarded to this computer, bind mounts opened in SFTP, health checks, recent logs); a new Clean Up… lists what would be removed and how much space it frees before running.
  - The log viewer is now a tab of its own: choose the number of lines and time range, filter by level, filter and highlight keywords, follow new lines, with times in your local time zone.
  - Jump between processes, services, containers and ports; listening ports merge IPv4 and IPv6 and show the container that publishes them; web ports can be opened in your browser (forwarded to this computer automatically, until the connection closes).
  - Without passwordless sudo, actions that need root (starting and stopping services and timers, enabling them at boot, ending other users' processes) can run in the terminal instead; the confirmation shows the exact command, and the page refreshes when it finishes.
  - The panel can be used entirely from the keyboard; Ctrl+Shift+O (⇧⌘O on macOS) opens the Overview.
- **Resource status bar** at the bottom of terminals: a full mode (fixed positions, yellow and red above thresholds, the fullest disk, load per core, a small network chart) and a compact mode (latency, CPU and memory, plus anything that needs attention). Switch in Settings or by right-clicking the bar.
- **MCP server**: `termlet mcp` lets AI tools such as Claude Code, Claude Desktop, Cursor and Codex list hosts, run commands and transfer files, with the same approvals, audit log and dangerous-command rules, and without handing credentials to the AI. Settings → Command-line tool gives the configuration for each tool.
- **Cloud sync** can use S3-compatible storage and GitHub Gist; **scheduled backups** make a full backup daily or weekly and keep only the latest few.
- **Connections**:
  - A proxy command (ProxyCommand) is confirmed on each computer before it first runs; groups can set a proxy command; failures show the exit code and error output.
  - X11 forwarding (per host; untrusted mode by default).
  - Share local proxy: lends this computer's HTTP proxy to a server that can't reach the internet, with ready-made settings and undo commands for apt, dnf, yum, Docker and more.
  - When a server has no SFTP, file management and the command-line tool's uploads and downloads use SCP.
  - OpenSSH certificates: signing in with a private key presents the `-cert.pub` certificate next to it, or one you choose for a host or credential profile; private keys in the keychain can carry a certificate, whose details are shown; you're warned in the terminal when a certificate (including a jump host's) is about to expire. Settings → Host Keys can trust host CAs (importable from `@cert-authority` lines in known_hosts), so host certificates they sign need no fingerprint confirmation.
- **Files**: open a remote folder in VS Code or Zed (shown when the editor is installed); transfer progress on the Windows taskbar button, the macOS Dock, and Linux taskbars that support the Unity launcher interface (such as Ubuntu Dock and KDE).
- **Terminal**: session recording (asciicast format; input isn't recorded by default) and a playback tab (seek, speed, search; uses the recording's colors by default); command suggestions from your command history (off by default; needs shell integration).
- **Tabs and windows**: move a tab to a new window or another window, or drag it out of the window; terminals stay connected, transfers keep going, and port forwards and remote files open in the editor move along with it.
- **Vertical tabs**: Settings → General can put the tabs in a column on the left, grouped by host if you like, or collapsed into a narrow strip of icons (with badges for disconnected, bell, new output and so on; hover to expand); split panes get a group each, and the list works from the keyboard.
- **Open at startup**: chosen hosts or a local terminal; **title bar toolbar**: show, hide and reorder buttons, with a More menu when they don't fit.
- **Import** hosts from Electerm and Netcatty (saved passwords only when you tick the option).
- **Interface size**: 90%–150%, following Windows' text size by default.
- **Japanese and Korean** for the interface and the Windows installer (whose license notice shows in English).
- Windows arm64 and Linux arm64 packages (experimental: tested in continuous integration, not on real hardware).

### Changed

- Host tools: confirmation dialogs name the host and the exact command; the row being acted on shows progress and then the result; with passwordless sudo the permanent "not root" notice is gone and the Network page shows every process name; colors mean the same thing on every page; the split between list and details can be dragged; common actions appear on the row under the pointer; the panel remembers the last page per host; when an action fails, the reason appears on its row and under the info line (expand or copy it) instead of covering the panel title.
- Terminal rendering is faster (0–17% per frame).
- Confirmation and alert dialogs scale with the interface size; the macOS View menu can zoom the interface in and out and reset its size.

### Fixed

- The host tools panel sometimes showed the host of another tab (after clicking in the panel, while the window was in the background, or after a dialog closed), which could lead to acting on the wrong host.
- Without D-Bus the Services page showed "0 services" with no explanation; following logs from the context menu didn't use sudo.
- Containers with bind mounts lost their Compose project grouping.
- Uploading with trz inside tmux sometimes went unrecognized and never started.

### Security

- The program log no longer records the output of host tools commands (which may contain sensitive data from the server), only a summary of the action and its result.

### Usage statistics

- The interface language (`lang`) gains two values, `ja` and `ko` (Japanese and Korean interfaces).

## 0.2.1 (2026-11-04)

### Changed

- The title bar shows the update status: while a new version downloads it shows the progress, and clicking it shows the size, speed and time left; once downloaded it offers to restart and install. Settings → About also shows the size and speed next to the progress bar. With automatic update checks turned off, the title bar doesn't prompt.

### Fixed

- On macOS, Linux and the Windows portable edition, a new version wasn't announced anywhere in the main window, only on the About page; the title bar now shows "New version available", and clicking it opens the download page at the instructions for your kind of installation.

## 0.2.0 (2026-11-04)

### Added

- Windows portable edition (`termlet-<version>-win-x64-portable.zip`): unzip and run; data stays in the data folder next to the program, and it doesn't change PATH or create shortcuts. The first time it opens, you choose between a master password (so it works on other computers too) and using it only on this computer.
- Linux also gets deb, rpm and AppImage packages: deb and rpm install their dependencies through the package manager and put the command-line tool at `/usr/bin/termlet`; the AppImage runs as a single file. Settings → Command-line tool explains the setup for each.
- The tab menu gains Close Others, Close to the Right and Close All (they act on that pane and ask once for everything that needs confirming) and Show Host in Sidebar (also in the command palette); middle-clicking a tab closes it.
- In master password mode, the master password can be changed under Settings → Security; this affects only this computer.
- A key's public key can be exported to a file (.pub).
- Settings for the cursor shape (block, bar or underline) and cursor blinking; a shape set by the running program takes precedence.
- Windows: closing the window can minimize Termlet to the notification area (turn it on under Settings → General; off by default); sessions keep running, and you can restore or quit from the tray icon.
- The terminal reports light/dark theme changes: when the interface or terminal colors switch between light and dark, programs that support it, such as Neovim and Claude Code, switch too.
- macOS: Option can act as the Meta key; Termlet stays in the Dock after its last window closes, and clicking the icon opens a window again; quitting from the Dock, shutting down or logging out asks first when connections or transfers are open; the Window menu lists open windows in the Chinese interfaces too. These haven't been tested on a real Mac yet.

### Changed

- When the tabs don't fit, the mouse wheel scrolls the tab bar sideways.
- The resource details in the status bar no longer run off the terminal: long lists of network interfaces and disks scroll, and the heading shows the number of interfaces.

## 0.1.3 (2026-11-03)

Includes the changes in 0.1.1 and 0.1.2.

### Added

- The main window remembers its position, size and whether it was maximized, and opens there next time; if that screen is no longer connected, it opens centered on the main screen.
- The "⋯" button in the SFTP list header (or right-clicking the header) lets you choose whether to show size, modified time and permissions; the choice is remembered.
- Settings → About now links to the website, changelog, feedback email, license agreement and third-party licenses; "Copy version info" copies the version, system and architecture, ready to paste into a bug report.

### Changed

- The SFTP file list shows the modified time by default: as a pane narrows, permissions go first, then size, and the time last. Times use a compact form, the same in both panes, and hovering shows the full time to the second.

### Fixed

- On Windows and Linux, Ctrl+C in the terminal didn't interrupt the running command (a problem in 0.1.0).
- With the window on a secondary screen that uses a different scale, a new window opened with Ctrl+Shift+N appeared in the wrong place.

## 0.1.0 (2026-11-03)

The first public version, for Windows x64 (Windows 10 1809 or later), macOS (Apple silicon, macOS 11 or later) and Linux x64 (glibc 2.35 or later, such as Ubuntu 22.04 and Debian 12). The macOS and Linux versions haven't been tested on real hardware yet and don't install updates automatically (they tell you about a new version and open the download page); the macOS package is only ad-hoc signed and not notarized, so it has to be allowed under System Settings → Privacy & Security the first time.

### Connections

- SSH, Telnet and serial ports; quick connect by typing `user@address`.
- Authentication: password, private key (OpenSSH, PEM, PuTTY ppk), SSH Agent / Pageant, and interactive authentication when the server asks for it; verification codes (TOTP) filled in automatically.
- Profiles and group defaults, so many hosts can share one set of credentials.
- Multi-hop jump hosts (up to 5), SOCKS / HTTP proxies and proxy commands, agent forwarding, and support for old devices that only offer legacy algorithms.
- Host key verification; a notice when the connection stops responding, automatic reconnection, and resuming in tmux.
- After connecting, Termlet identifies the remote system (one read-only command in a separate channel, not through the terminal; skipped silently if it fails, and can be turned off under Settings → Connection) and shows the system's logo in the host list and on terminal and SFTP tabs.
- Can be opened by bastion hosts such as JumpServer and NSFOCUS OSMS.

### Terminal

- Tabs, split panes and workspaces, a command palette, and duplicate sessions (sharing the connection); a terminal tab always shows the name it was created with (the host name, the local shell and so on), with titles set by remote programs in its tooltip.
- Sync input, and a compose bar (send to many terminals, or run on many hosts and compare the output).
- Snippets (with parameters, and an optional snippet bar) and command history.
- Paste protection, sudo password filling, session logs, keyword highlighting, new-output markers on background tabs and notifications when long commands finish.
- 26 built-in terminal color schemes, set per host and per group, plus importing scheme files from Windows Terminal, iTerm2, Xshell, MobaXterm and others.
- Resource monitor and network latency; a host tools panel (processes, systemd services, Docker, network connections).
- Encoding switch (GBK, Big5), rz / sz and trzsz, pasting screenshots.
- Customizable shortcuts: Ctrl-based on Windows and Linux, with one-click Xshell and MobaXterm key presets; ⌘-based on macOS like Terminal.app and iTerm2 (the SFTP file list follows Finder), with every Control combination going to the terminal. Custom shortcuts are saved per platform, so each keeps its own after syncing. The kitty keyboard protocol.
- Local shells (PowerShell, Command Prompt, Git Bash and more, plus WSL distributions, on Windows; bash, zsh, fish and more on macOS and Linux).

### Files

- Two-pane SFTP with drag-and-drop between local and remote; a transfer queue, resuming transfers and reconnecting automatically.
- Changing permissions, following the terminal directory, editing remote files, opening SFTP as root, and remote file name encodings (GBK, Big5); the file lists can be used entirely from the keyboard.
- File management inside WSL.

### Keys and port forwarding

- Key library: import, generate (Ed25519, RSA), deploy public keys, export.
- Local, dynamic (SOCKS) and remote port forwarding, reconnecting automatically after a drop.

### Command-line tool and AI

- The `termlet` command: list hosts, run commands (also in a terminal already open in Termlet), upload and download single files.
- Off by default and allowed per host, with optional separate credentials for the command-line tool; the credentials never leave Termlet.
- When Termlet isn't open, `termlet` starts it in the background (can be turned off in Settings).
- Dangerous commands are blocked or need approval, and every call goes into an audit log.
- One-click installation of the Agent Skill (Claude Code, Codex and others).

### Data and security

- Encrypted credentials, with the master key in the system keychain (Windows Credential Manager, the macOS keychain, or the Secret Service on Linux; a master password when none is available); app lock (lock password, or Windows Hello on Windows).
- Importing hosts from `~/.ssh/config`, Xshell, FinalShell, MobaXterm, Tabby, Termora and WindTerm; exporting them as a Termlet host file or ssh_config.
- Encrypted full backups (restorable on another computer) and daily local snapshots.
- Sync between computers through a local folder or WebDAV, end-to-end encrypted and merged item by item.

### Privacy and diagnostics

- Anonymous usage statistics: on by default, sent at most once a day, with nothing that identifies this computer; turn them off any time or view the exact message to be sent under Settings → About → Privacy (see the [privacy notice](https://termlet.dev/en/privacy/)).
- Sending crash reports automatically: off by default; once on, only a scrubbed summary is sent, never memory dumps. A report the receiver rejects is not sent again and doesn't hold up later ones.
- Diagnostics (without host addresses, credentials or commands) and crash records kept on this computer.

### App

- Interface and setup wizard in 简体中文 (Simplified Chinese) / 繁體中文 (Traditional Chinese, Taiwan usage) / English; when following the system, Traditional Chinese is used on systems set to Taiwan, Hong Kong or Macao. Light / dark themes (or following the system).
- Wrapped Chinese descriptions and hints in the interface follow the usual line-breaking rules: punctuation such as full stops and commas never starts a line, opening brackets and quotation marks never end one, and dashes and ellipses aren't split across lines.
- Groups and sections in the host list start collapsed, and the ones you expand stay expanded after a restart; after you create or edit a host or group, the tree expands to it and selects it.
- System and brand logos (from Simple Icons): for identified remote systems, for Git Bash, bash, zsh, nushell and WSL distributions under This Computer, on the Docker tab of host tools, and in the command-line tool's approval dialog (when Claude Code or Gemini CLI makes the request). "Icons" (Color / Monochrome) under Settings → General applies to both file icons and these logos.
- On macOS, an app menu bar (Termlet, Shell, Edit, View, Window, Help) lists the common commands with their shortcuts; ⌘Q asks first about open connections, unfinished transfers and unsaved files.
- Windows setup wizard: installs for the current user only, with no administrator rights needed. The Linux tar.gz comes with `install.sh`, which adds Termlet to the application menu and links `termlet` into `~/.local/bin` without root.
- Automatic updates on Windows from Termlet's download site `dl.termlet.dev`, falling back to GitHub Releases (github.com/termlet/termlet), with signature verification. macOS and Linux check and verify the same way, then tell you about the new version and open the download page. Each release comes with a signed `SHA256SUMS` for checking by hand (see [Checking your download](README.en.md#checking-your-download)).
