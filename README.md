# Filum

Filum is a native Rust and GTK 3 file explorer for Omarchy and other Linux desktops.

[![Filum demo showing file previews, the Drop Shelf, Move to folder, and cloud drives](assets/Filum-demo.webp)](assets/Filum-silent.mp4)

[Watch the silent demo in 1080p](assets/Filum-silent.mp4) · 40 seconds

## Install on Omarchy

Download and extract the Linux x86-64 archive from the [latest release](https://github.com/dsskaggs-ai/Filum/releases/latest). From the extracted directory, run:

```sh
./install.sh
```

The installer uses pacman to install missing GTK 3, Poppler, and FFmpeg packages. It may prompt for your sudo password. PDF and video previews are available on first launch. Filum installs under `~/.local/bin` and appears as **Filum** in your application launcher.

The same installer also works from a source checkout. On Omarchy it installs missing build tools before compiling. On other Linux distributions, install GTK 3, Poppler (`pdftoppm`), and FFmpeg with your package manager. Building from source also requires Cargo, pkg-config, and GTK 3 development files.

To run from source, use `cargo run --locked -- ~/Downloads`.

## Browse and organize

- **Sort and filter.** Use the column headings or sort menu to order by name, date modified, type, size, or extension. Reverse the order with the arrow next to the sort menu. The view menu controls whether folders sort separately and whether hidden files appear. The search field filters the current folder as you type.
- **Preview.** Select a file to see supported images and UTF-8 text in the preview pane. PDFs show the first page, and videos show a thumbnail. Use **Open** to launch the file in its default app.
- **Move or copy.** Select one or more files and right-click **Move to folder…** or **Copy to folder…**. Open a location from the left of the picker, then select a destination or double-click to browse deeper. **New folder** creates a destination. **Move here** confirms the move. If a destination already contains a name, Filum reports the conflict and preserves both originals.
- **Collect with the Drop Shelf.** Drag items into the shelf, or select them and press **Ctrl+Shift+S**. Drag one chip or use **Drag all** to transfer them to a folder or a compatible app. Dropping into Filum copies the items. The shelf menu can move or copy the collection through the picker. Shelf entries are references and persist when Filum closes.
- **Float the shelf.** Click the window icon in the Drop Shelf or press **Ctrl+S**. If Hyprland tiles it, toggle floating with your window manager shortcut. The window title is `Filum Drop Shelf` if you want to match it in your Hyprland window rules.

Use **Ctrl+L** to enter a location, **Ctrl+F** to filter, **Ctrl+H** for hidden files, **Alt+Left/Right** for history, **Alt+Up** for the parent folder, **F5** to refresh, and **F6** to move the selection.

## Connect Google Drive or OneDrive

```sh
sudo pacman -S --needed rclone fuse3
```

1. Click **Add cloud drive**, choose a provider, and enter a connection name.
2. Follow rclone’s sign-in flow in the terminal and browser. Use the refresh icon beside **Cloud Drives** when you finish.
3. Click the new entry to mount and open it. Mounted drives are also available in the move picker. Click the eject icon beside the drive to unmount it.

Filum also lists remotes you previously configured in rclone. If your terminal is not detected automatically, run `rclone config` directly and use **Refresh cloud drives**. Your credentials stay in rclone’s configuration. Drives use rclone’s VFS write cache, so a file operation can finish in Filum while rclone is still uploading it. Wait for uploads to complete before disconnecting a drive.

## Omarchy Open, Save, and Show in Folder

The desktop integrations are opt-in. From the extracted Filum archive, install or upgrade Filum and enable both services:

```sh
./install.sh --omarchy-integration
```

If Filum is already installed, you can enable integration without reinstalling by running `python3 omarchy/setup.py enable` from the archive. The setup installs user-level D-Bus activation files and makes Filum the preferred FileChooser backend, with GTK as the fallback. It overrides **Super+Shift+F** and **Super+Alt+Shift+F** in your Hyprland bindings, restarts the user portal service, and preserves your folder MIME association. No system-wide D-Bus files are changed.

Log out and back in to release the FileManager1 name if Folio already owns it. Check activation from a terminal in your new session:

```sh
python3 omarchy/setup.py status
xdg-mime query default inode/directory
```

The first command should report that Filum owns `org.freedesktop.FileManager1`. The second should print `io.github.filum.Filum.desktop` if Filum is your default for regular folder opens. You can select it with `xdg-mime default io.github.filum.Filum.desktop inode/directory`.

On your Omarchy laptop, test Chrome’s upload and Save As dialogs, then choose **Show in Folder** from Chrome Downloads and check that the download is selected. Try Open and Save in one native app and one Flatpak that use the XDG portal. Also check multiple selection, folder selection, and the overwrite prompt. Open two simultaneous dialogs and cancel one. Finally, try `xdg-open ~/Downloads` and both file-manager shortcuts, then repeat after a fresh login. Apps with their own built-in pickers can have their own settings.

To restore the prior portal and shortcut settings, run this command from the same archive and log out and back in:

```sh
python3 omarchy/setup.py rollback
```

Rollback restores the original files and removes overrides created by the setup. If any managed file has changed since setup, it reports that file and retains the backup instead of overwriting your edits.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## License

[MIT](LICENSE)
