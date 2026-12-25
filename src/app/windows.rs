//! Windows startup environment.
//!
//! The Linux startup probes have no Windows counterpart: there is no
//! `/dev/dri` tree to read Mesa from and no bubblewrap sandbox to disable.
//! What is left is the interface renderer, and GTK does not reach the renderer
//! that works here on its own.
//!
//! gvsbuild builds GTK with DirectComposition patched out, so GSK's GL
//! renderer cannot realize a `GdkWin32Toplevel` on this platform and fails
//! with "OpenGL requires Direct Composition" for every surface. Measured with
//! `GSK_DEBUG=renderer` — GTK 4 rejects `GTK_DEBUG=renderer` as an unknown
//! value — GTK then settles on `GskCairoRenderer`, which is what this port has
//! always drawn with. Asking for it up front keeps that
//! renderer and skips a failed GL realization per surface. An explicit
//! `GSK_RENDERER` in the environment still wins.
pub(super) fn prepare() {
    // When the executable is installed or unpacked next to its GTK runtime,
    // point GLib's loader at the bundled gdk-pixbuf modules and let the
    // loader find the DLLs beside the executable. A launcher .bat used to do
    // this; an installed Start Menu shortcut or a default-browser launch has
    // no launcher, so the executable must prepare its own environment.
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let loaders = dir.join("lib\\gdk-pixbuf-2.0\\2.10.0\\loaders");

        if loaders.is_dir() && std::env::var_os("GDK_PIXBUF_MODULEDIR").is_none() {
            unsafe {
                std::env::set_var("GDK_PIXBUF_MODULEDIR", &loaders);
            }
        }

        if let Some(path) = std::env::var_os("PATH") {
            let mut entries = vec![dir.to_path_buf()];

            entries.extend(std::env::split_paths(&path));

            if let Ok(joined) = std::env::join_paths(entries) {
                unsafe {
                    std::env::set_var("PATH", joined);
                }
            }
        }
    }

    let existing = std::env::var("GSK_RENDERER")
        .ok()
        .filter(|value| !value.trim().is_empty());

    if let Some(existing) = existing {
        eprintln!("Interface renderer: {existing} (GSK_RENDERER is set)");

        return;
    }

    unsafe {
        std::env::set_var("GSK_RENDERER", "cairo");
    }

    eprintln!(
        "Interface renderer: cairo (GSK's GL renderer needs Direct Composition, \
         which this GTK build does not have)"
    );
}
