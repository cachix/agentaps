{ pkgs, lib, ... }: {
  packages = with pkgs; [
    pkg-config
    lychee
    nodejs
    clang
    trunk
    python312
  ] ++ lib.optionals stdenv.hostPlatform.isLinux [
    dbus
    alsa-lib
    gtk4
    qt6.qtbase
    fontconfig
    freetype
    libxcb
    libxkbcommon
    wayland
    vulkan-loader
    libglvnd
  ];

  enterShell = lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
    unset NIX_CFLAGS_COMPILE NIX_LDFLAGS

    # Host Vulkan drivers can require a newer glibc than the shell provides.
    export XDG_DATA_DIRS="''${XDG_DATA_DIRS:-/usr/local/share:/usr/share}:${pkgs.mesa}/share"
  '';

  languages.rust = {
    enable = true;
    channel = "stable";
    version = "1.97.1";
    targets = [ "wasm32-unknown-unknown" ];
  };

  env = lib.mkMerge [
    (lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
      LIBRARY_PATH = lib.makeLibraryPath [
        pkgs.libglvnd
      ];
      LD_LIBRARY_PATH = lib.makeLibraryPath [
        pkgs.gtk4
        pkgs.qt6.qtbase
        pkgs.fontconfig
        pkgs.freetype
        pkgs.libxcb
        pkgs.libxkbcommon
        pkgs.wayland
        pkgs.vulkan-loader
        pkgs.libglvnd
      ];
    })
    {
      CC_wasm32_unknown_unknown = "${pkgs.llvmPackages.clang-unwrapped}/bin/clang";
    }
  ];
}
