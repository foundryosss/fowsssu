# IsoForge

**Write ISO and IMG files to USB drives — verified, safe, and fast.**

IsoForge is a native Linux tool for making bootable USB drives from disk images,
with a GTK 4 window and a scriptable command-line tool. It does the same job as
Etcher, with several safety checks Etcher does not do:

| | IsoForge | balenaEtcher |
|---|---|---|
| Runtime | Native Rust binary, no Electron | Electron |
| Image format detection | From the file's magic bytes; a mislabelled `.iso` that is really `.xz` still works | From the file extension |
| Compressed input | `.gz`, `.xz`, `.bz2`, `.zst`, decompressed while writing | Yes |
| Checksum before erasing | Uses a `.sha256` / `SHA256SUMS` file next to the image, or `--sha256`. A mismatch stops **before** the drive is touched | No |
| Read-back verification | SHA-256 of the drive contents, read after the kernel cache is dropped | Yes |
| Protects system disks | Refuses any drive that holds `/`, `/boot`, `/home`, `/usr`, swap, or is in use by LVM/RAID/LUKS | Only by filtering |
| Internal drives | Hidden and refused unless you opt in | Hidden by default |
| Confirmation | Type the device name (`sdb`) in the CLI; a dialog in the GUI | Click |
| Privilege | The GUI stays unprivileged and asks `pkexec` for one authorization, with a clear polkit message | Runs as root |
| Automation | `--json` event stream, `--yes`, exit codes | Limited |
| Drive changes | Rescans every 2 s, so a newly plugged drive appears without a restart | Yes |

IsoForge only targets Linux. It is not a Windows or macOS app.

## Build

Requirements: Rust (stable, `cargo`), `pkg-config`, and on Debian/Ubuntu:

```sh
sudo apt install build-essential pkg-config liblzma-dev libgtk-4-dev libadwaita-1-dev
```

(`libgtk-4-dev` and `libadwaita-1-dev` are only needed for the GUI. The CLI builds without them.)

```sh
cd linux
make build                 # target/release/isoforge and target/release/isoforge-gui
sudo make install          # installs to /usr: binaries, desktop entry, icon, polkit policy
```

## Command line

```sh
isoforge list                       # USB and removable drives (--all for internal ones)
isoforge info ubuntu-24.04.iso.xz   # what the image is and how big it will be
sudo isoforge write ubuntu.iso /dev/sdb
```

`write` shows a plan first: the image, the drive, the checksum status, and what
verification it will do. Then it asks you to type the device name (`sdb`) to confirm.

Options:

- `--sha256 HEX` — expected SHA-256 of the image. Without it, `<image>.sha256`
  or `SHA256SUMS` in the same folder is used if present.
- `--no-verify` — skip reading the drive back (not recommended).
- `--no-eject` — do not power the drive down when finished.
- `-y` / `--yes` — skip the prompt. Required with `--json`.
- `--json` — one JSON event per line on stdout (`phase`, `progress`, `log`,
  `done`, `error`). The GUI uses this.
- `--allow-internal` — allow writing to a non-USB, non-removable drive.

Exit status is 0 on success and 1 on any error. A failed checksum or a refused
target exits 1 **before** anything is erased.

## Desktop app

Launch **IsoForge** from your applications menu, or run `isoforge-gui [image]`.
The interface is built with libadwaita, so it follows your desktop's light or dark style.
The window has three steps, left to right:

1. **Image** — click the **+** (or drop an ISO/IMG file on the window). The
   format and size are shown; **Remove** clears it.
2. **Target** — click the drive icon, or **Select**/**Change**, to pick a drive
   from a list. Protected drives are listed but cannot be picked. The list
   refreshes as drives are plugged in or removed.
3. **Flash!** — confirm the erase, and the progress bar shows the write and the
   verification. The **Details** panel below holds the full log.

When you confirm, the GUI starts `pkexec isoforge write …`. The system asks for
your password once, and the progress bar follows the CLI's JSON events. Closing
the window during a write is refused until it finishes.

**Preferences** (gear icon) — changes apply immediately and are saved to
`~/.config/isoforge/settings.json`:

- *Verify after writing* — read the drive back and compare hashes (on by default).
- *Eject when finished* — power the drive down when done (on by default).
- *Show internal drives* — offer non-USB drives too (off by default).
- *Require a checksum* — refuse images with no `.sha256` / `SHA256SUMS` to check.
- *Dark theme* — on by default.

**Help** (info icon) — a short guide and safety summary, plus **About** with
the version, license and project link.

## What is checked, in order

1. **Image** — its format is read from its first bytes. Its size and an ISO 9660
   or boot-signature marker are recorded.
2. **Checksum** — if a SHA-256 is known, the image is hashed in full *before* any
   drive is touched. A mismatch stops the job.
3. **Target** — must be a whole drive (`/dev/sdb`, not `/dev/sdb1`) that:
   - reports media and is not write-protected,
   - is not in use as swap, held by LVM/RAID/LUKS, or mounted at a system path,
   - is USB or removable (unless `--allow-internal`),
   - is at least as large as the image.
4. **Preparation** — mounted volumes on the drive are unmounted, and the target is
   re-checked. The drive is then opened with `O_EXCL`, so the kernel refuses if
   anything else (including an auto-mounter) gets hold of it during the write.
5. **Write** — streamed in 4 MiB chunks, with periodic `fdatasync` so the progress
   bar tracks the real device rather than the page cache.
6. **Verify** — the drive is read back, the page cache for it is dropped, and the
   hash is compared with the hash of what was written.
7. **Eject** — `eject` powers the drive down so it can be unplugged.

## Layout

```
linux/
  crates/isoforge-core/   engine: source decoding, drive discovery, safety, writer, job
  crates/isoforge-cli/    `isoforge` command-line tool
  crates/isoforge-gui/    `isoforge-gui` GTK 4 app
  data/                   desktop entry, polkit policy, icon (SVG)
  Makefile                build / install
```

## Testing

```sh
make test                                   # unit and pipeline tests
sudo ISOFORGE_TEST_DEVICE=/dev/loop0 \
  cargo test -p isoforge-core --test loop_device -- --ignored   # DESTROYS /dev/loop0
```

The pipeline tests write every supported format to a file and compare the result
byte-for-byte. The ignored test writes to a real block device and reads it back.

## Limitations (please read before relying on it)

- The write path has been run against a loop block device, a plain file, and a
  mounted loop device (where it correctly refuses with `EBUSY`). It has **not yet
  been run on physical USB sticks**, on which the USB-specific sysfs detection
  (`usb` path check) and eject behaviour still need a real-hardware check.
- Writing a compressed image cannot know its size in advance. If it turns out larger
  than the drive, the write stops partway with an error. The drive is then not usable
  until rewritten. Checking the image first with `--sha256` does not prevent this.
- Not yet included: persistence partitions, a built-in distro catalogue, ZIP input,
  and Secure Boot key handling.

## License

MIT, like the rest of this repository.
