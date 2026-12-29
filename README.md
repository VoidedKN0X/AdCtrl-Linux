# AdCtrl for Linux phones

[![Tests](https://github.com/VoidedKN0X/AdCtrl-Linux/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/VoidedKN0X/AdCtrl-Linux/actions/workflows/ci.yml) [![Latest release](https://img.shields.io/github/v/release/VoidedKN0X/AdCtrl-Linux?label=release)](https://github.com/VoidedKN0X/AdCtrl-Linux/releases/latest) [![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

A native GTK4/libadwaita version of [AdCtrl](https://github.com/VoidedKN0X/AdCtrl), the app that
controls your [AdGuard Home](https://github.com/AdguardTeam/AdGuardHome) DNS server, for Linux
phones (postmarketOS/Alpine, Phosh). Written in Rust against AdGuard Home's REST API, with the
Android app's **Ctrl Tonal** look: every screen built from deep tones of one colour family (soft
light ones in light mode) taken from your phone's accent colour or AdCtrl's own green, solid
rounded cards, a floating pill tab bar and an Overview header that blur what scrolls under them, and the system's own fonts. No Android runtime, no
emulation, no web view.

## Screenshots

<p>
  <img src="data/screenshots/1-overview.png" width="200" alt="Overview: share of blocked queries, live chart and the protection switch">
  <img src="data/screenshots/2-queries.png" width="200" alt="Query log with filters and search">
  <img src="data/screenshots/3-filters.png" width="200" alt="Blocklists, custom rules, services and rewrites">
</p>

## Features

Everything AdCtrl for Android does, on a Linux phone:

**Overview**: the share of queries blocked as one big number that counts up, with a "live" chip
and a chart that draws itself in, a protection card in the accent colour with its switch with pause for
30 seconds up to 8 hours (with a countdown) or until turned back on, **pause at a set time** (once
or every day, sent by the phone; AdGuard Home switches protection back on by itself), statistics
for the last day to 90 days, queries vs. blocked over time, top domains, blocked domains, clients
and upstreams (tap a domain or client to see its queries), the attention list (protection paused
or off, filtering off, failing filter lists, updates, statistics off), server info, clearing the
DNS cache, checking for and installing AdGuard Home updates, and the last known state (stored
encrypted) when the server can't be reached.

**Queries**: the live query log with search, filters (blocked, allowed, processed, rewritten,
malware, adult) and infinite scroll, the matched rule and list for every answer, everything about
a query (answer, upstream answer, timing, upstream, cache, DNSSEC, client, protocol, whois), and
**Block this domain** / **Allow this domain** (also **for this client only**) for one host, the
host and its subdomains or the whole domain: the exact rule is shown before saving, your own
opposite rules are offered for removal, all servers at once if you like, and **Undo** puts your
rules back. **Check host** shows how AdGuard Home would answer any domain, for a client and query
type.

**Filters**: filtering on/off and the update interval, blocklists and allowlists (add with 45
well-known lists to pick from, rename, change address, switch on/off, remove, update now), the
custom rules editor with line numbers, highlighting, search, mistake hints with fixes, and a look
at the added and removed lines before saving (unsaved edits are kept while switching tabs),
blocked services with search and a pause schedule per weekday, DNS rewrites (add, change, delete,
switch on/off one by one or all), and safe browsing, parental control and safe search per engine.

**Clients**: every device, the ones you added and the ones AdGuard Home found, with search,
filters and query counts; one client's activity (its newest 500 queries, never stored), most
queried and most blocked domains, its own settings (filtering, safe browsing, parental control,
safe search, blocked services, upstreams, query log and statistics), adding a found device as a
client, changing name, addresses and tags, blocking a device entirely through the access list
(also in allowlist mode), and a **temporary pause for one device** (10 minutes to 8 hours; blocking
comes back by itself).

**You**: servers (switch, add, change address or sign-in, read-only mode, remove), **Copy
settings to another server** (compare, then make the other server match: lists, rules, rewrites,
blocked services, protection switches and clients, after a confirmation), **Upstream DNS**
(upstream, fallback, bootstrap and private reverse DNS servers, upstream mode, cache, with
**Test upstreams** before applying), **DNS server settings** (how blocked names are answered,
how long that answer is remembered, rate limit and who it never applies to, DNSSEC, IPv6, EDNS
Client Subnet), **Query log and statistics** (on/off, how long they're kept,
anonymised IPs, clear and reset), **Encryption** status with the days the certificate has left,
and **DHCP** leases and static leases when AdGuard Home's own DHCP server is on.

**Notifications**: AdCtrl's own background checks every 15 to 120 minutes (protection turned off,
paused longer than expected, server unreachable, filter lists not updating, AdGuard Home updates),
**push through ntfy** (AdCtrl subscribes to its own secret ntfy topic; anything that posts to the
push address, such as a cron job on your router, makes it check at once), a live countdown while
protection is paused, and a notification if a device's pause couldn't be ended.
With [NtfyCtrl](https://github.com/VoidedKN0X/NtfyCtrl-Linux) installed and switched on, AdCtrl doesn't keep running for this: NtfyCtrl's small service wakes it for each push or check. It then only keeps running while a timed pause waits.

**Safe by design**: AdCtrl only connects to the servers you added (every other address is refused,
redirects are never followed), plain HTTP only for addresses on your own network or Tailscale (or AdGuard Home
running on the phone itself) after a warning, trust-on-first-use pinning of self-signed certificates by their SHA-256 fingerprint,
read-only mode, passwords in the keyring, the **app lock** with its own PIN (600,000 rounds of
PBKDF2; your server passwords are sealed with it while AdCtrl is locked), fingerprint unlock
through fprintd, a wait after wrong PINs that survives restarts, "lock again" after 0 to 60 minutes
away or only at restart, **Confirm changes** before anything changes on a server, and "Forgot PIN?",
which asks for the phone's own password and erases everything AdCtrl keeps here, the lock last.

**Everything else**: export and import of AdCtrl's settings and server list (the Android app's file
format; passwords and certificates are never in the file), the app shortcuts as launcher actions
(Pause protection, Query log, Search the query log, Blocked queries), System/Light/Dark/Black
themes, **Colour from wallpaper** (all tones from the phone's accent colour; on by default),
**Reduce transparency**, **Live countdown**, tablet layout, two small easter eggs, and English,
Dutch, French and German following the phone's language.

**Short vibrations** when you switch tabs, flip a switch or type your PIN; a firmer one after a wrong
PIN. They follow the phone's own feedback setting (feedbackd): on silent nothing vibrates. The app has
no switch of its own for them.

### Push through ntfy

Turn on **Check in the background** and **Check when ntfy pushes** under Settings › Notifications,
enter your ntfy server (or `https://ntfy.sh`) and tap **Push address** to copy it. Treat it like a
password. On an OpenWrt router running AdGuard Home, one cron line checks every 5 minutes:

```sh
*/5 * * * * uclient-fetch -q -O /dev/null --post-data=check 'https://ntfy.example.com/upAbC123?up=1'
```

## Install on your phone (postmarketOS / Alpine, aarch64)

**With apk (recommended).** Add the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk) to the phone once (three commands, in its README), then:

```sh
sudo apk add adctrl
```

It installs in `/usr` with everything it needs, and updates with the rest of the system (`sudo apk upgrade`, or GNOME Software's updates).

**Or by hand, from a release:**

Download `AdCtrl-Linux-<version>-aarch64-alpine.tar.gz` from the
[latest release](https://github.com/VoidedKN0X/AdCtrl-Linux/releases/latest), then on the phone:

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring
tar xzf AdCtrl-Linux-*-aarch64-alpine.tar.gz && cd AdCtrl-Linux-*-aarch64-alpine
sh install.sh
```

Open AdCtrl and enter the address you open AdGuard Home's web interface on (like
`https://adguard.example.com` or `192.168.0.2:3000`; without `http://` AdCtrl uses HTTPS), and the
username and password you sign in with there. AdGuard Home v0.107.37 or newer.

## Built by GitHub

**Built by GitHub, not on a personal computer.** Releases are built by [GitHub Actions](.github/workflows/ci.yml)
from the code in this repository, natively on aarch64 in Alpine edge, after the tests pass; the job that
builds has no secrets and the job that publishes runs none of the app's code.

**Check a download.** Compare `sha256sum AdCtrl-Linux-<version>-aarch64-alpine.tar.gz` with the SHA-256 in
the release notes, and check where it was built with the [GitHub CLI](https://cli.github.com/):
`gh attestation verify AdCtrl-Linux-<version>-aarch64-alpine.tar.gz -R VoidedKN0X/AdCtrl-Linux --signer-workflow VoidedKN0X/ctrl-apk/.github/workflows/app-release.yml`
(the release workflow is shared by all Ctrl apps and lives in the Ctrl apk repository).

## Privacy

AdCtrl only talks to the AdGuard Home servers you add (and, if you turn on push, the ntfy server
you enter). No analytics, no crash reports, no third parties. Passwords stay in the phone's keyring;
the app lock can seal them with your PIN. **Run in the background** (Settings › Notifications) decides
whether AdCtrl keeps running after you close it: off, nothing of AdCtrl runs or starts at login.

## Security

Found a security problem? Please don't open a public issue: [report it privately](https://github.com/VoidedKN0X/AdCtrl-Linux/security/advisories/new). [SECURITY.md](SECURITY.md) says what counts, which versions get fixes and how releases are built and protected.

## Not possible on Phosh

**Hide in screenshots** and **Hide in recent apps** (apps can't hide
themselves from screenshots or the app switcher there), the Android battery-optimisation advice
(Linux has no per-app battery limits; AdCtrl keeps running in the background and starts at login
while background checks or timed jobs need it, unless you turn off **Run in the background**), Android 16 Live Updates in the status bar (the live
countdown is a regular notification), the
wallpaper's full Material You scheme (Phosh offers one accent colour, so "Colour from wallpaper"
works the tones out from it, as Android does for its own colour), hiding notification text on the lock screen (that's Phosh's
own setting), confirming "Forgot PIN?" with the phone's screen lock (its password instead), and
the Android Keystore (passwords and keys live in the keyring, gnome-keyring, instead). On
Android the ntfy app receives pushes; here AdCtrl subscribes to the ntfy server itself, so it does
connect to the ntfy server you enter.

## Development

Building from source and testing: [DEVELOPMENT.md](DEVELOPMENT.md).

## Support the project

AdCtrl is free and open source. If it's useful to you, you can support development on [GitHub Sponsors](https://github.com/sponsors/VoidedKN0X). Bugs and ideas are welcome in the [issue tracker](https://github.com/VoidedKN0X/AdCtrl-Linux/issues). Starring the repo helps too.

## The Ctrl series

Native apps for self-hosted services and everyday tools, all with the same design. Most of them exist for Android and for Linux phones (postmarketOS / Phosh). The Android apps install from their Releases page or the [CtrlF-Droid](https://github.com/VoidedKN0X/CtrlF-Droid) F-Droid repo, the Linux apps with apk from the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk).

| App | What it's for | Android | Linux |
| --- | --- | --- | --- |
| **AdCtrl** (this app) | Control your AdGuard Home DNS server | [AdCtrl](https://github.com/VoidedKN0X/AdCtrl) | [AdCtrl-Linux](https://github.com/VoidedKN0X/AdCtrl-Linux) |
| ArrCtrl | Radarr, Sonarr, Prowlarr, Bazarr, qBittorrent, autobrr and Cleanuparr in one app | [ArrCtrl](https://github.com/VoidedKN0X/ArrCtrl) | [ArrCtrl-Linux](https://github.com/VoidedKN0X/ArrCtrl-Linux) |
| AskCtrl | Chat with Claude, OpenAI and your own AI servers, with your own keys | [AskCtrl](https://github.com/VoidedKN0X/AskCtrl) | [AskCtrl-Linux](https://github.com/VoidedKN0X/AskCtrl-Linux) |
| AuthCtrl | Offline two-factor authenticator with an encrypted vault | [AuthCtrl](https://github.com/VoidedKN0X/AuthCtrl) | [AuthCtrl-Linux](https://github.com/VoidedKN0X/AuthCtrl-Linux) |
| BeamCtrl | TV remote for phones with an IR blaster | [BeamCtrl](https://github.com/VoidedKN0X/BeamCtrl) | – |
| BinCtrl | Waste collection calendar for Belgium, with reminders | [BinCtrl](https://github.com/VoidedKN0X/BinCtrl) | [BinCtrl-Linux](https://github.com/VoidedKN0X/BinCtrl-Linux) |
| CallCtrl | Phone app: dialer, call history and in-call screen | [CallCtrl](https://github.com/VoidedKN0X/CallCtrl) | – |
| CameraCtrl | Private camera with RAW (DNG) on every lens | [CameraCtrl](https://github.com/VoidedKN0X/CameraCtrl) | [CameraCtrl-Linux](https://github.com/VoidedKN0X/CameraCtrl-Linux) |
| ChatCtrl | Matrix chat client for matrix.org and self-hosted Synapse | [ChatCtrl](https://github.com/VoidedKN0X/ChatCtrl) | [ChatCtrl-Linux](https://github.com/VoidedKN0X/ChatCtrl-Linux) |
| ClockCtrl | Alarms, timers, stopwatch and world clock | [ClockCtrl](https://github.com/VoidedKN0X/ClockCtrl) | [ClockCtrl-Linux](https://github.com/VoidedKN0X/ClockCtrl-Linux) |
| ContactCtrl | Contacts: browse, edit, import and export | [ContactCtrl](https://github.com/VoidedKN0X/ContactCtrl) | – |
| CordCtrl | Unofficial, native Discord client | [CordCtrl](https://github.com/VoidedKN0X/CordCtrl) | [CordCtrl-Linux](https://github.com/VoidedKN0X/CordCtrl-Linux) |
| CraftyCtrl | Manage Minecraft servers on Crafty Controller | [CraftyCtrl](https://github.com/VoidedKN0X/CraftyCtrl) | [CraftyCtrl-Linux](https://github.com/VoidedKN0X/CraftyCtrl-Linux) |
| DateCtrl | Calendar for the calendars on your phone and your accounts | [DateCtrl](https://github.com/VoidedKN0X/DateCtrl) | [DateCtrl-Linux](https://github.com/VoidedKN0X/DateCtrl-Linux) |
| DiagCtrl | Offline phone tests and reports | [DiagCtrl](https://github.com/VoidedKN0X/DiagCtrl) | – |
| DocCtrl | Private, offline viewer for PDFs, e-books and comics | [DocCtrl](https://github.com/VoidedKN0X/DocCtrl) | [DocCtrl-Linux](https://github.com/VoidedKN0X/DocCtrl-Linux) |
| FilesCtrl | File manager with NFS, SMB, SFTP, FTP and WebDAV | [FilesCtrl](https://github.com/VoidedKN0X/FilesCtrl) | [FilesCtrl-Linux](https://github.com/VoidedKN0X/FilesCtrl-Linux) |
| FluxCtrl | Native Fluxer chat client with voice and video calls | [FluxCtrl](https://github.com/VoidedKN0X/FluxCtrl) | [FluxCtrl-Linux](https://github.com/VoidedKN0X/FluxCtrl-Linux) |
| FrigateCtrl | Watch and review your Frigate NVR cameras | [FrigateCtrl](https://github.com/VoidedKN0X/FrigateCtrl) | [FrigateCtrl-Linux](https://github.com/VoidedKN0X/FrigateCtrl-Linux) |
| GalleryCtrl | Private, offline gallery with an encrypted vault | [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) | [GalleryCtrl-Linux](https://github.com/VoidedKN0X/GalleryCtrl-Linux) |
| HomeCtrl | Native app for your Home Assistant | [HomeCtrl](https://github.com/VoidedKN0X/HomeCtrl) | [HomeCtrl-Linux](https://github.com/VoidedKN0X/HomeCtrl-Linux) |
| ImmichCtrl | Photos and backup for your Immich server | [ImmichCtrl](https://github.com/VoidedKN0X/ImmichCtrl) | [ImmichCtrl-Linux](https://github.com/VoidedKN0X/ImmichCtrl-Linux) |
| JellyCtrl | Movies, shows, music and Live TV from Jellyfin | [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl) | [JellyCtrl-Linux](https://github.com/VoidedKN0X/JellyCtrl-Linux) |
| LijnCtrl | Live De Lijn bus and tram departures | [LijnCtrl](https://github.com/VoidedKN0X/LijnCtrl) | [LijnCtrl-Linux](https://github.com/VoidedKN0X/LijnCtrl-Linux) |
| LinkCtrl | Connect your phone and computer (KDE Connect) | [LinkCtrl](https://github.com/VoidedKN0X/LinkCtrl) | [LinkCtrl-Linux](https://github.com/VoidedKN0X/LinkCtrl-Linux) |
| LumenCtrl | Private, offline photo and video editor | [LumenCtrl](https://github.com/VoidedKN0X/LumenCtrl) | [LumenCtrl-Linux](https://github.com/VoidedKN0X/LumenCtrl-Linux) |
| MailCtrl | Email for Gmail and Proton Mail | [MailCtrl](https://github.com/VoidedKN0X/MailCtrl) | [MailCtrl-Linux](https://github.com/VoidedKN0X/MailCtrl-Linux) |
| MapsCtrl | Private, offline maps and navigation | [MapsCtrl](https://github.com/VoidedKN0X/MapsCtrl) | [MapsCtrl-Linux](https://github.com/VoidedKN0X/MapsCtrl-Linux) |
| MemoCtrl | Notes on your Memos server | [MemoCtrl](https://github.com/VoidedKN0X/MemoCtrl) | [MemoCtrl-Linux](https://github.com/VoidedKN0X/MemoCtrl-Linux) |
| NaviCtrl | Music player for Navidrome servers | [NaviCtrl](https://github.com/VoidedKN0X/NaviCtrl) | [NaviCtrl-Linux](https://github.com/VoidedKN0X/NaviCtrl-Linux) |
| NtfyCtrl | Shared ntfy push service for the Ctrl apps, with topics and history | – | [NtfyCtrl-Linux](https://github.com/VoidedKN0X/NtfyCtrl-Linux) |
| PaperCtrl | Scan and browse documents on Paperless-ngx | [PaperCtrl](https://github.com/VoidedKN0X/PaperCtrl) | [PaperCtrl-Linux](https://github.com/VoidedKN0X/PaperCtrl-Linux) |
| PrintCtrl | Bambu Lab printers through Bambuddy, and Spoolman spools | [PrintCtrl](https://github.com/VoidedKN0X/PrintCtrl) | [PrintCtrl-Linux](https://github.com/VoidedKN0X/PrintCtrl-Linux) |
| ProxCtrl | Manage your Proxmox VE server | [ProxCtrl](https://github.com/VoidedKN0X/ProxCtrl) | [ProxCtrl-Linux](https://github.com/VoidedKN0X/ProxCtrl-Linux) |
| RecorderCtrl | Private, offline voice recorder | [RecorderCtrl](https://github.com/VoidedKN0X/RecorderCtrl) | [RecorderCtrl-Linux](https://github.com/VoidedKN0X/RecorderCtrl-Linux) |
| ReelCtrl | Video and music player for the files on your phone and network streams | [ReelCtrl](https://github.com/VoidedKN0X/ReelCtrl) | [ReelCtrl-Linux](https://github.com/VoidedKN0X/ReelCtrl-Linux) |
| RideCtrl | Offline maintenance, fuel and mod log for your vehicles | [RideCtrl](https://github.com/VoidedKN0X/RideCtrl) | [RideCtrl-Linux](https://github.com/VoidedKN0X/RideCtrl-Linux) |
| SeerrCtrl | Request movies and shows on Seerr / Jellyseerr | [SeerrCtrl](https://github.com/VoidedKN0X/SeerrCtrl) | [SeerrCtrl-Linux](https://github.com/VoidedKN0X/SeerrCtrl-Linux) |
| SendCtrl | Send files and text to nearby devices with LocalSend | [SendCtrl](https://github.com/VoidedKN0X/SendCtrl) | [SendCtrl-Linux](https://github.com/VoidedKN0X/SendCtrl-Linux) |
| ShutterCtrl | Remote control and photo transfer for Canon cameras | [ShutterCtrl](https://github.com/VoidedKN0X/ShutterCtrl) | – |
| SkyCtrl | Weather, air quality, pollen and warnings for your places | [SkyCtrl](https://github.com/VoidedKN0X/SkyCtrl) | [SkyCtrl-Linux](https://github.com/VoidedKN0X/SkyCtrl-Linux) |
| SoundCtrl | JBL headphones and speakers, without the account | [SoundCtrl](https://github.com/VoidedKN0X/SoundCtrl) | – |
| SumCtrl | Offline calculator, unit converter and work tools | [SumCtrl](https://github.com/VoidedKN0X/SumCtrl) | [SumCtrl-Linux](https://github.com/VoidedKN0X/SumCtrl-Linux) |
| SynapseCtrl | Administer your Matrix Synapse server | [SynapseCtrl](https://github.com/VoidedKN0X/SynapseCtrl) | [SynapseCtrl-Linux](https://github.com/VoidedKN0X/SynapseCtrl-Linux) |
| TalkCtrl | Cardo intercom settings, radio and updates | [TalkCtrl](https://github.com/VoidedKN0X/TalkCtrl) | – |
| TapoCtrl | Tapo plugs, bulbs and cameras on your home network | [TapoCtrl](https://github.com/VoidedKN0X/TapoCtrl) | [TapoCtrl-Linux](https://github.com/VoidedKN0X/TapoCtrl-Linux) |
| TextCtrl | Private SMS and MMS messaging | [TextCtrl](https://github.com/VoidedKN0X/TextCtrl) | – |
| TrueCtrl | Monitor and manage your TrueNAS server | [TrueCtrl](https://github.com/VoidedKN0X/TrueCtrl) | [TrueCtrl-Linux](https://github.com/VoidedKN0X/TrueCtrl-Linux) |
| TubeCtrl | YouTube without ads, with SponsorBlock, Return YouTube Dislike and DeArrow | [TubeCtrl](https://github.com/VoidedKN0X/TubeCtrl) | [TubeCtrl-Linux](https://github.com/VoidedKN0X/TubeCtrl-Linux) |
| VaultCtrl | Bitwarden and Vaultwarden password manager | [VaultCtrl](https://github.com/VoidedKN0X/VaultCtrl) | [VaultCtrl-Linux](https://github.com/VoidedKN0X/VaultCtrl-Linux) |
| WakeCtrl | Keep the screen awake, per app or while charging | [WakeCtrl](https://github.com/VoidedKN0X/WakeCtrl) | – |
| WrtCtrl | Manage your OpenWrt router | [WrtCtrl](https://github.com/VoidedKN0X/WrtCtrl) | [WrtCtrl-Linux](https://github.com/VoidedKN0X/WrtCtrl-Linux) |

## License

GPL-3.0-only, like AdCtrl.
