{ pkgs, lib }:
let
  runtimeLibraries = with pkgs; [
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
  isLinux = pkgs.stdenv.hostPlatform.isLinux;
in
{
  rust = {
    channel = "stable";
    version = "1.97.1";
    targets = [ "wasm32-unknown-unknown" ];
  };

  buildInputs = lib.optionals isLinux (
    [
      pkgs.dbus
      pkgs.alsa-lib
    ]
    ++ runtimeLibraries
  );

  tools = with pkgs; [
    pkg-config
    lychee
    nodejs
    clang
    trunk
    python312
  ];

  shellHook = lib.optionalString isLinux ''
    unset NIX_CFLAGS_COMPILE NIX_LDFLAGS

    # Host Vulkan drivers can require a newer glibc than the shell provides.
    export XDG_DATA_DIRS="''${XDG_DATA_DIRS:-/usr/local/share:/usr/share}:${pkgs.mesa}/share"
  '';

  env = {
    CC_wasm32_unknown_unknown = "${pkgs.llvmPackages.clang-unwrapped}/bin/clang";
  }
  // lib.optionalAttrs isLinux {
    LIBRARY_PATH = lib.makeLibraryPath [ pkgs.libglvnd ];
    LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibraries;
  };
}
