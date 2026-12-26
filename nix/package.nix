{
  lib,
  rustPlatform,
  pkg-config,
  sqlite,
  libmtp,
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
      ../tests
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [ pkg-config ];
  # SQLite: the database of the activities and the samples. libmtp: a watch
  # in MTP mode. Both the libraries of the system, through pkg-config.
  buildInputs = [
    sqlite
    libmtp
  ];

  meta = {
    description = "Pulls the files of a Garmin watch on USB into a directory, without duplicates";
    homepage = "https://github.com/menduz/garmin-sync";
    license = lib.licenses.gpl3Only;
    platforms = lib.platforms.linux;
    mainProgram = "garmin-sync";
  };
}
