{
  description = "garmin-sync: pulls the files of a Garmin watch on USB into a directory, without duplicates";

  # The NixOS module uses the nixpkgs of the system. This input builds the
  # package and the checks of this flake.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.11";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.callPackage ./nix/package.nix { };
      });

      nixosModules.default = ./nix/module.nix;

      checks = forAllSystems (pkgs: {
        # The build runs the tests of cargo.
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
        # The module in a virtual machine: the udev rule, the user service,
        # and a copy from a directory.
        module = pkgs.testers.runNixOSTest (import ./nix/test.nix { module = self.nixosModules.default; });
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rustfmt
            clippy
            pkg-config
            sqlite
            libmtp
          ];
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
