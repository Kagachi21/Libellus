//! Pixel inputs the operating system owns: capture, clipboard and scanner.
//!
//! This module is the one place that starts an operating-system command to get
//! pixels. It writes a PNG to a caller-named path and returns; encoding that PNG
//! into a PDF is [`crate::pdf::images::images_to_pdf`]'s job, and decoding it is
//! [`crate::pdf::xobject::InputImage`]'s job. There is no second raster path and
//! no second PDF writer behind any of the three inputs.
//!
//! **No new dependency and no `unsafe`.** The platform APIs are reached through
//! commands the operating system already provides: PowerShell/.NET on Windows,
//! `screencapture` and `swift` on macOS, and X11/SANE utilities on Linux. That
//! is a deviation from "no external binary except pdfium"
//! (`native/docs/ARCHITECTURE.md` §1) and is recorded in `DEVIATIONS.md`. It is
//! chosen over a blind FFI binding because this workspace cannot compile: a
//! wrapper around an unverified system library would leave the owner with a
//! build error he did not cause, while a missing utility here is a readable
//! message naming the utility and the other route in.
//!
//! A refusal always names the API or utility. An empty scanner list would claim
//! the machine has no scanner, which is a lie this module refuses to tell.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::error::{CoreError, CoreResult, ErrorCode};
use crate::scan::ScanDevice;

/// Windows PowerShell 5.1 is present on every supported Windows desktop. `-STA`
/// is required for the clipboard's apartment-threaded API.
const WINDOWS: &str = "powershell";

/// One honest sentence about the platform route, printed by both surfaces.
pub const PLATFORM_LIMITATION: &str = "Capture, clipboard and scanner inputs are obtained through utilities the operating system already provides and are written through the images-to-PDF entry point. No third-party driver is bundled. If the named utility is missing, the reason names it and the saved-PNG route still works.";

/// A unique PNG path in the system temporary directory.
///
/// The caller owns the file after this returns. The app deletes it when the job
/// that read it finishes; a CLI run leaves it for the operating system's own
/// temporary-file cleanup.
pub fn scratch_png(prefix: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "libellus-{prefix}-{}-{nanos}.png",
        std::process::id()
    ))
}

fn refusal(what: &str, reason: &str, detail: &str) -> CoreError {
    CoreError::new(ErrorCode::Unsupported)
        .with_message(format!(
            "{what} could not be completed. {reason} Save the image as PNG and use Import image instead."
        ))
        .with_detail(detail)
}

fn reason_of(output: &Output) -> String {
    for bytes in [&output.stderr, &output.stdout] {
        let text = String::from_utf8_lossy(bytes).trim().to_string();
        if !text.is_empty() {
            // A script's error can be long; the first line is the cause and the
            // rest is a stack trace the user cannot act on.
            let first = text.lines().next().unwrap_or(&text).trim();
            return first.chars().take(180).collect();
        }
    }
    "the utility reported no reason".to_string()
}

fn run(program: &str, args: &[&str], what: &str, detail: &str) -> CoreResult<Output> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| {
            refusal(
                what,
                &format!("The utility {program} could not be started: {error}."),
                detail,
            )
        })?;
    if !output.status.success() {
        return Err(refusal(
            what,
            &format!("{program} stopped: {}", reason_of(&output)),
            detail,
        ));
    }
    Ok(output)
}

fn require_png(dest: &Path, what: &str, detail: &str) -> CoreResult<()> {
    match fs::metadata(dest) {
        Ok(info) if info.len() > 0 => Ok(()),
        Ok(_) => Err(refusal(
            what,
            "the utility wrote an empty file.",
            detail,
        )),
        Err(error) => Err(refusal(
            what,
            &format!("no PNG was written: {error}."),
            detail,
        )),
    }
}

/// Captures the primary screen to `dest` as PNG.
pub fn capture_to_png(dest: &Path) -> CoreResult<()> {
    let what = "Screen capture";
    let detail = "capture_failed";
    let dest = dest.to_string_lossy().into_owned();

    #[cfg(target_os = "windows")]
    {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
$g.Dispose()
$bmp.Save($args[0], [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
"#;
        run(WINDOWS, &["-NoProfile", "-NonInteractive", "-STA", "-Command", script, &dest], what, detail)?;
    }
    #[cfg(target_os = "macos")]
    {
        run("/usr/sbin/screencapture", &["-x", "-t", "png", &dest], what, detail)?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // Three common screen utilities, in preference order. Trying them here
        // rather than asking the user to configure one keeps the command useful
        // on a plain X11 install and on a GNOME one.
        let candidates: [(&str, &[&str]); 3] = [
            ("import", &["-window", "root"]),
            ("gnome-screenshot", &["-f"]),
            ("scrot", &[]),
        ];
        let mut tried = Vec::new();
        let mut succeeded = false;
        for (program, prefix) in candidates {
            let mut args: Vec<&str> = prefix.to_vec();
            args.push(&dest);
            match Command::new(program).args(&args).output() {
                Ok(output) if output.status.success() => {
                    succeeded = true;
                    break;
                }
                Ok(_) => tried.push(program.to_string()),
                Err(_) => tried.push(program.to_string()),
            }
        }
        if !succeeded {
            return Err(refusal(
                what,
                &format!("none of {} is installed.", tried.join(", ")),
                detail,
            ));
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        return Err(refusal(what, "this target has no named capture API.", detail));
    }
    require_png(Path::new(&dest), what, detail)
}

/// Copies an image from the clipboard to `dest` as PNG.
pub fn clipboard_image_to_png(dest: &Path) -> CoreResult<()> {
    let what = "Clipboard image import";
    let detail = "clipboard_image_failed";
    let dest = dest.to_string_lossy().into_owned();

    #[cfg(target_os = "windows")]
    {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$image = [System.Windows.Forms.Clipboard]::GetImage()
if ($null -eq $image) { exit 3 }
$image.Save($args[0], [System.Drawing.Imaging.ImageFormat]::Png)
$image.Dispose()
"#;
        let output = Command::new(WINDOWS)
            .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script, &dest])
            .output()
            .map_err(|error| {
                refusal(what, &format!("PowerShell could not be started: {error}."), detail)
            })?;
        if output.status.code() == Some(3) {
            return Err(refusal(
                what,
                "the clipboard holds no image. Copy an image first, or save it as PNG.",
                "clipboard_empty",
            ));
        }
        if !output.status.success() {
            return Err(refusal(
                what,
                &format!("PowerShell stopped: {}", reason_of(&output)),
                detail,
            ));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let script = r#"
import AppKit
let pasteboard = NSPasteboard.general
guard let image = NSImage(pasteboard: pasteboard),
      let tiff = image.tiffRepresentation,
      let bitmap = NSBitmapImageRep(data: tiff),
      let png = bitmap.representation(using: .png, properties: [:]) else { exit(3) }
try png.write(to: URL(fileURLWithPath: CommandLine.arguments.last!))
"#;
        run("swift", &["-e", script, &dest], what, detail)?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut child = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", "image/png", "-o"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| {
                refusal(
                    what,
                    &format!("xclip could not be started: {error}."),
                    detail,
                )
            })?;
        let output = child.wait_with_output().map_err(|error| {
            refusal(what, &format!("xclip stopped: {error}."), detail)
        })?;
        if !output.status.success() || output.stdout.is_empty() {
            return Err(refusal(
                what,
                "the clipboard holds no image the X11 clipboard could provide as PNG.",
                "clipboard_empty",
            ));
        }
        fs::write(&dest, &output.stdout).map_err(|error| {
            refusal(what, &format!("the clipboard image could not be saved: {error}."), detail)
        })?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        return Err(refusal(what, "this target has no named clipboard API.", detail));
    }
    require_png(Path::new(&dest), what, detail)
}

/// Lists scanners through the platform's own API.
pub fn scan_devices() -> CoreResult<Vec<ScanDevice>> {
    #[cfg(target_os = "windows")]
    {
        let script = r#"
$manager = New-Object -ComObject WIA.DeviceManager
foreach ($device in $manager.DeviceInfos) {
  $name = $device.DeviceID
  try { $name = $device.Properties.Item('Name').Value } catch {}
  Write-Output ($device.DeviceID + [char]9 + $name)
}
"#;
        let output = run(WINDOWS, &["-NoProfile", "-NonInteractive", "-STA", "-Command", script], "Scanner listing", "scan_list_failed")?;
        let text = String::from_utf8_lossy(&output.stdout);
        let devices = text
            .lines()
            .filter_map(|line| {
                let (id, name) = line.split_once('\t').unwrap_or((line, line));
                let id = id.trim();
                if id.is_empty() {
                    None
                } else {
                    Some(ScanDevice {
                        id: id.to_string(),
                        name: name.trim().to_string(),
                    })
                }
            })
            .collect();
        return Ok(devices);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let output = run("scanimage", &["-L"], "Scanner listing", "scan_list_failed")?;
        let text = String::from_utf8_lossy(&output.stdout);
        let devices = text
            .lines()
            .filter_map(|line| {
                let rest = line.split_once('`')?.1;
                let (id, tail) = rest.split_once('`')?;
                let name = tail
                    .split_once(" is a ")
                    .map(|(_, name)| name.trim().to_string())
                    .unwrap_or_else(|| id.to_string());
                Some(ScanDevice {
                    id: id.to_string(),
                    name,
                })
            })
            .collect();
        return Ok(devices);
    }
    #[cfg(target_os = "macos")]
    {
        // ImageKit is an Objective-C framework. It is the one platform API this
        // build still names without calling; the refusal is core's own, so the
        // CLI and the GUI report the same sentence.
        return Err(crate::scan::ScanRefusal::PlatformNotWired { api: "ImageKit" }.error());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        return Err(crate::scan::ScanRefusal::NoBackend.error());
    }
}

/// Scans one page from `device` at `dpi` to `dest` as PNG.
pub fn scan_page_png(device: &str, dpi: u16, dest: &Path) -> CoreResult<()> {
    let what = "Scanner page";
    let detail = "scan_failed";
    let dest = dest.to_string_lossy().into_owned();

    #[cfg(target_os = "windows")]
    {
        let script = r#"
$manager = New-Object -ComObject WIA.DeviceManager
$connected = $null
foreach ($device in $manager.DeviceInfos) {
  if ($device.DeviceID -eq $args[0]) { $connected = $device.Connect(); break }
}
if ($null -eq $connected) { exit 4 }
$item = $connected.Items.Item(1)
try { $item.Properties.Item('6146').Value = [int]$args[1] } catch {}
try { $item.Properties.Item('6147').Value = [int]$args[1] } catch {}
$image = $item.Transfer()
$image.Save($args[2], '{B96B3CAF-0728-11D3-9D7B-0000F81EF32E}')
"#;
        run(WINDOWS, &["-NoProfile", "-NonInteractive", "-STA", "-Command", script, device, &dpi.to_string(), &dest], what, detail)?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dpi = dpi.to_string();
        // `scanimage` writes the PNG to stdout; capturing it here keeps the
        // scanner command out of a shell and gives the error a stable sentence.
        let output = Command::new("scanimage")
            .args(["--device-name", device, "--resolution", &dpi, "--format", "png"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|error| refusal(what, &format!("scanimage could not be started: {error}."), detail))?;
        if !output.status.success() || output.stdout.is_empty() {
            return Err(refusal(what, &format!("scanimage stopped: {}", reason_of(&output)), detail));
        }
        fs::write(&dest, &output.stdout).map_err(|error| {
            refusal(what, &format!("the scan could not be saved: {error}."), detail)
        })?;
    }
    #[cfg(target_os = "macos")]
    {
        return Err(crate::scan::ScanRefusal::PlatformNotWired { api: "ImageKit" }.error());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        return Err(crate::scan::ScanRefusal::NoBackend.error());
    }
    require_png(Path::new(&dest), what, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scratch_png_is_unique_and_in_the_temporary_directory() {
        let first = scratch_png("capture");
        let second = scratch_png("capture");
        assert_eq!(first.parent(), Some(std::env::temp_dir().as_path()));
        assert_ne!(first, second);
        assert!(first.file_name().unwrap().to_string_lossy().ends_with(".png"));
    }

    #[test]
    fn the_platform_sentence_names_the_shared_entry_point() {
        assert!(PLATFORM_LIMITATION.contains("images-to-PDF"));
        assert!(PLATFORM_LIMITATION.contains("No third-party driver"));
    }
}
