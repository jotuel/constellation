# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0] - 2026-12-30

### New Features

- **Filesystem cache for space and room avatars** — Space and room avatars are now persisted per account under the XDG cache directory with `0o600` file permissions and automatic LRU eviction, so avatars render immediately on startup without re-downloading from the homeserver and are cleared on logout (#585).
- **Wider message bubbles** — Doubled the maximum message, sticker, and state bubble width from `600px` to `1200px` for better readability on larger displays.

### Bug Fixes

- **Fullscreen image preview overlay** — Fixed clicking an image, sticker, or custom emoji in chat failing to display the enlarged image preview overlay (#586).
- **Hardened URL preview fetching** — Direct OpenGraph preview fallback now streams responses with strict size caps (5 MB for images, 512 KB for HTML) and blocks requests and redirects targeting loopback, private, link-local, or local-network addresses.
- **Non-GStreamer build warnings** — Fixed compiler warnings when building without the optional `video-player` feature (`--no-default-features`).

### Performance

- **Bounded media and link-preview caches** — Capped in-memory image handle and URL preview caches to prevent unbounded memory growth during long sessions.
- **Pooled HTTP client for URL previews** — Reused a single shared HTTP client across OpenGraph preview and image fetches instead of creating a new client per request.
- **Precomputed login QR code** — Computed the QR code matrix once instead of re-encoding it on every frame redraw.

### Maintenance

- **Dependency updates** — Updated `libcosmic`, `rustls` (switched to `aws-lc-rs`), and narrowed `tokio` features.

## [0.4.0] - 2026-12-02

### New Features

- **Persist opened rooms and scroll positions across restarts** — Opened room tabs, the active room, and per-room scroll positions are now saved per account and restored on startup (#577, #583).
- **Dedicated Verification subpage** — Device verification in User Settings now opens in a dedicated subpage with back navigation and cancellation handling (#576, #582).

### Bug Fixes

- **`matrix.to` and event permalink navigation** — Fixed message permalink resolution and jumping across rooms, replies, pinned messages, and threads. Constellation now validates room membership, waits for initial pagination when needed, scrolls to and highlights the linked message, and keeps it centered across timeline updates and media loads (#568).
- **Login, registration, and QR authentication** — Fixed QR code login deadlocks, UIAA registration handling, and OAuth logout cleanup (#575), as well as clean logout/login transitions (#578).
- **Native COSMIC file chooser** — Replaced `rfd` with `cosmic::dialog::file_chooser` for opening and saving files (#579, #581).
- **About page icon** — Fixed the missing application icon on the About page (#531).
- **Security and media file handling** — Restricted file permissions to `0o600` on downloaded media (#537) and temporary video files (#530), and handled mutex lock poisoning gracefully during video playback readiness (#546).

### Performance

- **Faster startup and session restore** — Consolidated session restore into a single pass and switched to a faster SQLite store key derivation (#578).
- **Concurrent room, space, thread, and media loading** — Fetched room data (#540), space hierarchy and join rules (#542), thread unread counts (#544), and room image pack media (#569) concurrently, and capped timeline search backfill iterations (#543).
- **Search and autocomplete** — Optimized room search prefix matching (#564) and reduced string allocations in autocomplete filtering (#567).

### Maintenance

- **Dependency updates** — Upgraded `matrix-sdk` to 0.20, `livekit` to 0.12, and updated `libcosmic` (#580); replaced `pulldown-cmark` with the `markdown` features in `matrix-sdk` and `libcosmic` (#563).

## [0.3.0] - 2026-09-28

### New Features

#### Security & Encryption

- **Invisible cryptography and MSC4153 device verification** — Enforced cross-signing device trust per MSC4153. Encrypted room keys are withheld from non-cross-signed devices using `CollectStrategy::IdentityBasedStrategy` (`m.unverified`), and inbound messages require cross-signing with `TrustRequirement::CrossSignedOrLegacy`. Cross-signing identities are automatically bootstrapped on login, registration, and session restore. Added an in-app verification prompt banner if the current session is not cross-signed while other verified devices exist, and active security alert banners and desktop notifications if a contact's cross-signing identity changes (#481).

#### Chat & Tabs

- **Stickers and custom emojis (MSC2545)** — Send and display custom emojis and standalone stickers using the MSC2545 Image Packs specification. Timeline messages render standalone stickers in borderless presentation with reactions and action controls (reply, react, download, permalink), and render custom emojis inline from homeserver media cache with jumbomoji presentation for emoji-only messages. The composer emoji picker now features dedicated "Emojis" and "Stickers" tabs, shortcode autocomplete/search, and automatic substitution of recognized `:shortcode:` into MSC2545 HTML `<img>` tags. Room Settings allows administrators to create packs, upload images, and assign shortcodes, and User Settings provides management for globally subscribed room packs (#480).
- **Active Threads panel** — Added an "Active Threads" option to every room menu that opens a collapsible side panel displaying thread starters with recent activity, reply counts, and activity timestamps. Clicking a thread opens it as a tab in the room, with a jump button to navigate to the message in the timeline (#474).
- **Threads open as tabs** — Opening a thread now opens it as a tab in the chat header alongside rooms. Switch between rooms and open threads seamlessly, close thread tabs with `Ctrl+W`, tab close buttons, or `Escape`, and retain consistent access to room actions and the tab bar (#475).
- **Search results open as tabs** — Search queries now open in dedicated tabs alongside rooms and threads in the chat header, eliminating the separate search results view that previously hijacked the room timeline. Multiple searches can be kept open concurrently with their results preserved independently, switched between seamlessly, and closed via tab close buttons, right-click context menus, or `Ctrl+W` / `Escape` (#485).
- **Thread unread counts and offline support** — Leveraged Matrix 0.19's persistent `ThreadEventCache` to display unread badges on thread tabs and within the Active Threads panel. Thread tabs show unread counts (and mention indicators) when inactive and mark threads as read when viewed. Threaded conversations and active thread listings can now be accessed and browsed offline using local cached events and unread metrics (#493).
- **Homeserver URL previews** — Leveraged Matrix 0.19's `Media::get_media_preview()` endpoint to fetch OpenGraph previews directly via the homeserver rather than leaking client IP addresses through direct web scrapes. Rich URL preview cards display page title, description, domain/site name, and thumbnail images (including MXC and HTTP media) for links in timeline messages, and respect the "Display Media Previews" user preference (#492).
- **Search query language and autocomplete** — Use structured search filters directly from the header search bar: filter by room with `#room` or `in:room`, by sender with `@user` or `from:user`, by room type with `is:dm` or `scope:group`, and by date with `after:YYYY-MM-DD` or `before:YYYY-MM-DD`. Typing `#` or `@` opens a suggestions popover listing matching joined rooms or room members, which can be selected to complete the filter. Text search terms and phrase queries are sanitized to prevent homeserver and Tantivy parser syntax errors (#505).

#### Room List & Navigation

- **Rooms with activity section** — Moved unread rooms from the content pane's empty state into a dedicated "Rooms with activity" section at the top of the All Rooms sidebar list without duplicating rooms, and simplified the empty state placeholder (#482).

#### Settings

- **Modular settings subpages with navigation stack** — Refactored User Settings, Room Settings, Space Settings, and App Settings into dedicated subpages with stack-based back navigation, clean category overviews, live status summaries, and reusable UI components (#512, #513, #515, #516, #517).
- **Application About page** — Added a dedicated About page displaying application identity, release version, licensing terms, author information, and external resource links, accessible directly from the header user dropdown menu and the App Settings overview.

### Bug Fixes

- **Settings button text contrast** — Fixed low-contrast near-white text and chevrons on settings overview category buttons and header cards in light themes by applying custom list item button styling that inherits contextual text colors.
- **Settings subpage redundant titles** — Removed duplicate section headers across Application, Room, Space, and User settings subpages to align with libcosmic's two-row drawer header structure and eliminate visual clutter.
- **Device and session verification** — Fixed device verification when verifying this application from another device and when using this application to verify other devices. Incoming verification requests are now detected from both to-device and room events, notifying the user via desktop notifications and an in-app verification dialog card at the top of the window. The verification flow can be accepted, declined, verified via matching emojis, and completed directly from the dialog or within User Settings (#451).
- **Thread replies displayed in thread view** — Fixed an issue where the thread view only displayed the opening message and missed subsequent replies by enabling Matrix threading support in the client (#471).
- **Date dividers in thread view** — Rendered date dividers between messages in the threaded timeline, matching the main room timeline.
- **Nested thread button prevention** — Removed the "Start a new Thread" button on messages inside open threads and on existing thread replies.

- **Active Threads menu item icon** — Restored the icon on the Active Threads room menu button by switching to the standard `chat-symbolic` icon.
- **Search launches and updates on Enter** — Searches in the header search bar now launch and existing search tabs only update when Enter is pressed or the search submit button is clicked, preventing premature queries and tab modifications while typing (#503).
- **Search unfilters room list on launch and distinct close icon** — Pressing Enter or clicking submit to launch a search in a tab now stops filtering the room list in the sidebar, and the close search button uses the `window-close-symbolic` icon to distinguish it from the search icon (#507).
- **OAuth 2.0 / OIDC and QR login stability** — Fixed multiple issues affecting alternative login options: resolved a startup crash when restoring saved OIDC sessions, added missing device code authorization grant and client metadata so MSC4108 QR code login succeeds with Matrix Authentication Service (MAS), prevented logouts from disabling login buttons until restart, properly revoked OAuth session tokens on logout, ensured post-login UI (spaces sidebar, window title, image packs, ignored users) updates immediately upon signing in, buffered cold-start OIDC callback URIs until engine initialization finishes, cleanly released in-progress client state on login cancellation, and surfaced actionable error messages with the authorization URL if the system browser fails to launch (#483).
### Maintenance

- **Matrix Rust SDK 0.19 upgrade** — Upgraded `matrix-sdk` and associated crates (`matrix-sdk-ui`, `matrix-sdk-sqlite`, `matrix-sdk-base`, `matrix-sdk-store-encryption`, `matrix-sdk-test`) to 0.19.0, migrated message search to stream-based pagination, adopted renamed room subscription methods, and aligned `eyeball-im` and `ruma-events` dependencies.
- **Dependency updates** — Upgraded `livekit` to 0.9, `serial_test` to 4.0, and `hegeltest` to 0.48.

## [0.2.0] - 2026-09-08

### New Features

#### Chat & Tabs

- **Tabbed chat UI** — Open multiple chat rooms simultaneously in tabs across the chat header. Switch between open rooms, close tabs with `Ctrl+W` or tab close buttons, and access tab-level secondary actions (e.g. mark as read, leave room, copy permalink).
- **Open Graph link previews** — URLs displayed in chat messages automatically fetch and render rich Open Graph link previews (title, description, site name, domain, and thumbnail image) in a card container directly below the message text. Direct image URLs (including WebP, PNG, JPEG, GIF, SVG, and AVIF) automatically render as image preview cards.
- **Native text selection** — Replaced custom rich text rendering with libcosmic's native `SelectableText`, enabling standard text selection and copying across messages in the timeline.
- **Unread-room cards on empty state** — When no room is selected, the main chat pane displays joined rooms with unread messages as clickable cards (with avatar, name, and unread count) below the placeholder, serving as a quick jump-off point.
- **Composer drag-and-drop** — Files can now be dragged onto the message composer to attach them, in addition to the existing file-picker button.
- **Inline markdown links** — Markdown hyperlinks (`[text](url)`) are rendered as clickable Link widgets inside message bubbles in all rendering modes, rather than only as plain text.
- **Tasklists in markdown** — GitHub-flavored task lists (`- [ ]` / `- [x]`) now render as interactive checkboxes in markdown messages.
- **Copy permalink buttons** — Added copy-permalink buttons for individual messages and for rooms.

#### Navigation

- **Spaces in the COSMIC navigation bar** — Replaced the dedicated space switcher column with libcosmic's built-in navigation bar. Joined spaces are listed with both their display name and avatar (with a fallback icon for avatar-less spaces), alongside an "All rooms" entry. The navigation panel can be toggled from the header, and the room/space creation menu is now accessible from the header.
- **Unselect Space in switcher** — Added the ability to deselect the active space in the space switcher to view all rooms or close the space switcher.
- **Resizable main view section** — The split divider between the room switcher sidebar and the main chat area is now draggable and resizable using libcosmic's `PaneGrid`. The sidebar split ratio is persisted in COSMIC config.

#### Search

- **In-room message search** — Replaced the client-side fuzzy filter (which only searched the currently loaded timeline window) with a full-text search of the entire room history. Results include sender, timestamp, and body, with the surrounding context jumpable directly from a hit.
- **Server-side search with local fallback** — Search now prefers the homeserver's `/search` endpoint and falls back to the local seshat index when the server doesn't support it, so search works regardless of homeserver capability.
- **Cross-room (global) search** — When the search bar is active with no room selected, queries run across all joined rooms via the local seshat index. Each hit shows its room of origin, and a scope toggle (All / Direct Messages / Groups) narrows the working set. Clicking a result opens the originating room and jumps to the message.
- **Search pagination** — Message search results load in batches with a "Load more" control to page through additional hits.
- **Debounced public-rooms directory search** — Typing in the public rooms/spaces directory now debounces before querying, so fast typing no longer hammers the homeserver.

#### Media

- **In-app video playback** — Received video messages can now be played directly in the chat behind a "Play Video" button, with pause/resume control. Playback is powered by GStreamer, so any format your GStreamer plugins decode works. Requires GStreamer at runtime; the feature is controlled by the `video-player` Cargo feature (on by default).
- **Autoplay videos** — New "Autoplay Videos" setting (on by default): received videos start playing inline as soon as they arrive, looping and muted like GIFs. Toggle it off for manual, audio-enabled playback behind a play button. When the sender provided one, the video's thumbnail is shown on the play button.
- **Save received media to disk** — Image, file, video, and audio messages carry a download icon in the message action row; pressing it opens a save dialog and writes the actual file (decryption for encrypted rooms happens transparently).

#### Matrix Integration

- **Start DM from user permalink** — Opening a `matrix:` user permalink now starts a direct message with that user instead of erroring.
- **`matrix:` URI scheme handler** — Registered the `matrix:` URI scheme at the OS level (`.desktop` + metainfo), so `matrix.to` and matrix permalinks open Constellation directly.
- **Real QR code login (MSC4108)** — Replaced the non-functional QR login stub (which generated an invalid `matrix.to` URL no scanner could read) with the real MSC4108 sign-in flow from matrix-rust-sdk. The QR now encodes a valid binary `QrCodeData` payload that an existing Matrix device (e.g. Element Mobile) can scan to grant login, with full secure-channel establishment, check-code confirmation, OAuth device-authorization, and end-to-end encryption secret transfer.

#### Settings & Shortcuts

- **Customizable keyboard shortcuts** — Added a dedicated Keyboard Shortcuts settings page where users can view, record, and reset keybindings. Rebindable actions include room navigation, space-switcher toggle, timeline scrolling, and search focus, with global dispatch ensuring shortcuts do not fire while typing in input fields.
- **COSMIC Config persistence** — User settings are now stored via the COSMIC Config system instead of a custom JSON file, integrating with `cosmic-settings` and following the COSMIC desktop convention. (Note: existing `config.json` files from earlier alphas are not migrated — settings reset to defaults on first launch after upgrade.)

### Bug Fixes

- **Timeline scroll anchoring** — Anchored timeline scroll positions across window resizing, reflows, and remounts so that incoming messages or view changes do not cause jarring scroll jumps.
- **Empty state vs. unread state** — Fixed an issue where the empty state could erroneously display both unread cards and the empty placeholder simultaneously.
- **Search query in window title** — The active search query is now displayed in the window title while filtering room messages.
- **OIDC login actually completes** — OIDC/OAuth login (and QR login, which depends on it) previously hung on "Waiting for browser": the client was never registered with the homeserver's MAS, and the redirect URI was rejected for a non-lowercase scheme and double-slash form. Both are fixed — login now performs dynamic client registration and uses the MAS-compliant `fi.joonastuomi.constellation:/callback` redirect URI. A dedicated error is surfaced when the homeserver doesn't support OAuth.
- **Closed a homeserver URL spoofing vulnerability** — Homeserver input was matched with a loose `starts_with("http://127.0.0.1")` check, allowing look-alike hosts like `127.0.0.1.attacker.com` or `localhost@attacker.com` to bypass the localhost allowance. URLs are now parsed and validated by exact host (and userinfo is stripped), closing the spoofing vector across password, OIDC, and QR login.
- **Markdown links parsed in plain-text mode** — Fixed markdown links not being extracted when a message rendered in plain-text mode.
- **Video and audio messages rendered** — Received video and audio messages previously fell through to the plain-text fallback and showed only as text; they now render as proper media messages with download (and, for video, playback) actions.
- **Safe UTF-8 string slicing in Open Graph parser** — Fixed a potential panic when parsing Open Graph metadata or truncating descriptions from web pages containing multi-byte UTF-8 characters and emojis.
- **HTTP header compatibility for link previews** — Included standard `Accept` and `Accept-Language` headers in preview fetch requests to prevent HTTP 403 errors on strict hosts (such as Codeberg).
- **Avatar and file upload size limits** — Enforced size limits during file and avatar uploads to prevent excessive memory usage and potential out-of-memory crashes.
- **DBus name conversion** — Fixed a potential panic when converting invalid or unexpected characters in DBus service names.
- **SVG icon legibility** — Improved contrast and stroke visibility in application SVG icons.

### Security

- **Removed insecure secret-storage fallback** — Matrix credentials (session tokens, store passphrase) no longer fall back to being written as plaintext files when Keyring is unavailable; the failure now bubbles up as an error instead of silently leaking secrets to disk.
- **Homeserver fallback URL sanitization** — Stripped nested schemes and invalid prefixes in fallback homeserver URL handling to prevent HTTP downgrade attacks.
- **Restricted external URL schemes** — Prevented opening non-HTTP/HTTPS URLs when clicking external links to avoid unintended protocol execution.
- **HTTPS-only Open Graph requests** — Enforced HTTPS-only connections for Open Graph web requests, preventing cleartext HTTP transmission and interception.
- **Owner-only video temp file permissions** — Explicitly set `0o600` (read/write by owner only) permissions on temporary video media files on Unix platforms immediately upon creation.

### Performance Improvements

- **Incremental Open Graph link previews** — Updated timeline diff processing to incrementally fetch previews only for newly arrived URLs rather than refetching existing timeline previews.
- **Deferred space navigation rebuilds** — Used a dirty flag to avoid rebuilding the space navigation tree when room or space state has not changed.
- **Parallelized space children fetching** — Fetched space children concurrently using `try_join_all`, speeding up space hierarchy resolution.
- **Batched media fetches in search** — Batched avatar and media requests during search result loading to reduce request overhead.
- **O(1) timeline event lookup** — Replaced O(N) reverse search traversal with O(1) hash map lookups for timeline events during rendering.
- **Optimized room name and avatar resolution** — Reduced string clones and memory allocations during room name and avatar cache lookups.
- **Async store operations and avatar uploads** — Switched blocking filesystem I/O to asynchronous Tokio operations when clearing the Matrix store or uploading avatars.

## [0.1.0] - 2026-07-09

First alpha release. Usable, but expect bugs, missing features, and breaking changes before the eventual 1.0.


### New Features

- **UnifiedPush notifications** — Added support for UnifiedPush background notification handler, allowing real-time push notifications.
- **Room members & pinned messages panels** — Added collapsible side panels for viewing room members and pinned messages in the chat view.
- **Stable timeline scrolling** — Implemented stable timeline scrolling to prevent jumpy scroll behavior when new messages arrive.
- **Start from oldest unread** — Automatically scroll to and start from the oldest unread message when re-joining a chat room.
- **Plain-text URL parsing** — Added support for parsing plain-text URLs into clickable links in message bubbles across all rendering modes.
- **QR code login** — Implemented secure QR code login using a custom QR code scanner widget.
- **Location sharing** — Added support for viewing and sending shared locations.
- **MatrixRTC (LiveKit)** — Added experimental support for MatrixRTC group calls powered by LiveKit.
- **Multi-line chat editor** — Improved the message composer to support writing and editing multi-line messages easily.

### Bug Fixes

- Fixed a panic on start-up related to search index database corruption by automatically clearing the search index on cryptographic key mismatch (invalid MAC) or fresh store creation.
- Fixed an issue where trigger-happy system notifications would cause nested runtime panics by switching to the async notification API.
- Fixed reaction emoji rendering and interactions in chat bubbles.
- Strip reply fallback quotes from room list message previews to keep previews clean and legible.
- Fixed device verification status checks, enabled incoming room key requests, and moved the verification UI to a more intuitive location.
- Fixed a bug where message previews would display raw newline characters instead of space separation.
- Fixed a date divider bug to ensure date headers are only displayed for days containing actual, visible messages in the timeline.

### User Interface & Experience

- **Localized settings** — Fully translated User Settings and User Notification Settings into multiple languages.
- **Improved settings layout** — Stacked inputs and controls in settings pages to fit cleanly on narrow screens and mobile layouts.
- **Visual dividers** — Added subtle horizontal and vertical pane dividers to improve workspace boundaries in multi-pane layouts.
- **Unified timeline composer** — Redesigned the chat composer with a cohesive card-based UI that matches the timeline theme.
- **ListItem room lists** — Styled the sidebar room list with clean, consistent `ListItem` widgets.
- **Icon buttons in compact spaces** — Replaced text buttons with streamlined icon-only buttons in compact spaces and for destructive actions.
- **Search empty state** — Added localized helper text and clear illustration when search results are empty.
- **Close button tooltips** — Added helpful tooltips to the close buttons for the emoji picker and full-screen image viewer.

### Performance Improvements

- **Optimized localization allocations** — Prevented string allocation bottlenecks in `view_item` and view loops by caching and passing localized strings by reference.
- **Zero-allocation timeline items** — Pre-computed `TimelineEventItemId` and cached room event identifiers in the render loop to eliminate per-frame heap allocations.
- **Optimized thread rendering** — Pre-calculated thread root IDs and thread counts in background data models to avoid allocations during view traversal.
- **Optimized room name resolution** — Avoided string allocations per frame when resolving active room names in the main UI thread.
- **Media cache lookup optimization** — Eliminated unnecessary heap-allocated string copies during media cache lookups.
