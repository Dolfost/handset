{
	description = "handset - an Android phone as a webcam and a microphone for Linux";

	inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

	outputs = { self, nixpkgs }:
	let
		inherit (nixpkgs) lib;
		systems = [ "x86_64-linux" "aarch64-linux" ];
		forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
	in {
		# `nix build`, `nix run`, `nix profile install`.
		packages = forAllSystems (pkgs: rec {
			handset = pkgs.callPackage ./nix/package.nix { };
			default = handset;
		});

		# For a NixOS or home-manager config: `nixpkgs.overlays = [ handset.overlays.default ]`
		# and then `pkgs.handset`.
		overlays.default = final: _prev: {
			handset = final.callPackage ./nix/package.nix { };
		};

		# `programs.handset`: the package, the daemon as a user service and
		# /etc/handset/config.toml.
		nixosModules.default = import ./nix/module.nix self;

		# The package build runs `cargo test`.
		checks = forAllSystems (pkgs: {
			handset = self.packages.${pkgs.stdenv.hostPlatform.system}.handset;
		});

		devShells = forAllSystems (pkgs: {
			default = pkgs.mkShell {
				inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.handset ];
				packages = with pkgs; [ rust-analyzer clippy rustfmt cargo-edit scrcpy android-tools ];
				RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
			};
		});

		formatter = forAllSystems (pkgs: pkgs.nixfmt);
	};
}
