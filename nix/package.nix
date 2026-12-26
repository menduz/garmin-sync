{
  lib,
  rustPlatform,
  makeWrapper,
  jmtpfs,
}:
rustPlatform.buildRustPackage {
  pname = "garmin-sync";
  version = (lib.importTOML ../Cargo.toml).package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../src
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];

  # jmtpfs mounts a watch in MTP mode. Its libfuse runs the setuid
  # fusermount of NixOS (/run/wrappers/bin) by itself.
  postInstall = ''
    wrapProgram $out/bin/garmin-sync --prefix PATH : ${lib.makeBinPath [ jmtpfs ]}
  '';

  meta = {
    description = "Pulls the files of a Garmin watch on USB into a directory, without duplicates";
    homepage = "https://github.com/menduz/garmin-sync";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "garmin-sync";
  };
}
