# Stow Explorer

Stow is a native Rust and GTK 3 file explorer for Omarchy and other Linux desktops.

## Install on Omarchy

Download the Linux x86-64 archive from the [latest release](https://github.com/dsskaggs-ai/stow-explorer/releases/latest), extract it, and run this command from the extracted directory:

```sh
./install.sh
```

The installer uses pacman to install missing GTK 3, Poppler, and FFmpeg packages. It may prompt for your sudo password. PDF and video previews are available on first launch. Stow installs under `~/.local/bin` and appears as **Stow Explorer** in your application launcher.

The same installer also works from a source checkout. On Omarchy it installs missing build tools before compiling. On other Linux distributions, install GTK 3, Poppler (`pdftoppm`), and FFmpeg with your package manager. Building from source also requires Cargo, pkg-config, and GTK 3 development files.

To run from source, use `cargo run --locked -- ~/Downloads`.

## Browse and organize

- **Sort and filter.** Use the column headings or sort menu to order by name, date modified, type, size, or extension. Reverse the order with the arrow next to the sort menu. The view menu controls whether folders sort separately and whether hidden files appear. The search field filters the current folder as you type.
- **Preview.** Select a file to see supported images and UTF-8 text in the preview pane. PDFs show the first page, and videos show a thumbnail. Use **Open** to launch the file in its default app.
- **Move or copy.** Select one or more files and right-click **Move to folder…** or **Copy to folder…**. Open a location from the left of the picker, then select a destination or double-click to browse deeper. **New folder** creates a destination. **Move here** confirms the move. If a destination already contains a name, Stow reports the conflict and preserves both originals.
- **Collect with the Drop Shelf.** Drag items into the shelf, or select them and press **Ctrl+Shift+S**. Drag one chip or use **Drag all** to transfer them to a folder or a compatible app. Dropping into Stow copies the items. The shelf menu can move or copy the collection through the picker. Shelf entries are references and persist when Stow closes.
- **Float the shelf.** Click the window icon in the Drop Shelf or press **Ctrl+S**. If Hyprland tiles it, toggle floating with your window manager shortcut. The window title is `Stow Drop Shelf` if you want to match it in your Hyprland window rules.

Use **Ctrl+L** to enter a location, **Ctrl+F** to filter, **Ctrl+H** for hidden files, **Alt+Left/Right** for history, **Alt+Up** for the parent folder, **F5** to refresh, and **F6** to move the selection.

## Connect Google Drive or OneDrive

```sh
sudo pacman -S --needed rclone fuse3
```

1. Click **Add cloud drive**, choose a provider, and enter a connection name.
2. Follow rclone’s sign-in flow in the terminal and browser. Use the refresh icon beside **Cloud Drives** when you finish.
3. Click the new entry to mount and open it. Mounted drives are also available in the move picker. Click the eject icon beside the drive to unmount it.

Stow also lists remotes you previously configured in rclone. If your terminal is not detected automatically, run `rclone config` directly and use **Refresh cloud drives**. Your credentials stay in rclone’s configuration. Drives use rclone’s VFS write cache, so a file operation can finish in Stow while rclone is still uploading it. Wait for uploads to complete before disconnecting a drive.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```
