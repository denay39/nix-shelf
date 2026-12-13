{
  description = "NixShelf — Shelly-inspired Tauri v2 App Store for NixOS + Flatpak";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/dbaa3cd017689b25b77c33159b6bed67818c92d3";
  };

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      libraries = with pkgs; [
        webkitgtk_4_1
        gtk3
        cairo
        gdk-pixbuf
        glib
        dbus
        openssl
        librsvg
        libsoup_3
        atk
        pango
        harfbuzz
        glib-networking
      ];
    in
    {
      devShells.${system}.default = pkgs.mkShell {
        nativeBuildInputs = with pkgs; [
          rustc
          cargo
          pkg-config
          wrapGAppsHook3
        ];

        buildInputs = libraries;

        shellHook = ''
          export LD_LIBRARY_PATH=${pkgs.lib.makeLibraryPath libraries}:$LD_LIBRARY_PATH
          export XDG_DATA_DIRS=${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:$XDG_DATA_DIRS
          export GIO_EXTRA_MODULES=${pkgs.glib-networking}/lib/gio/modules:$GIO_EXTRA_MODULES
          export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
        '';
      };
    };
}
