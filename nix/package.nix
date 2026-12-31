{
	lib,
	rustPlatform,
	makeWrapper,
	scrcpy,
	android-tools,
	pipewire,
	libnotify,
}:

let
	manifest = (lib.importTOML ../Cargo.toml).package;
in
rustPlatform.buildRustPackage {
	pname = manifest.name;
	inherit (manifest) version;

	# Only what cargo needs (a test reads the example config), so README or
	# flake edits do not rebuild.
	src = lib.fileset.toSource {
		root = ../.;
		fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../src ../contrib/config.toml ];
	};

	cargoLock.lockFile = ../Cargo.lock;

	nativeBuildInputs = [ makeWrapper ];

	# The programs the daemon runs. They go after PATH, so what the user has
	# installed wins; ADB is how scrcpy is told which adb to use.
	postInstall = ''
		wrapProgram $out/bin/handset \
			--suffix PATH : ${lib.makeBinPath [ scrcpy android-tools pipewire libnotify ]} \
			--set-default ADB ${lib.getExe' android-tools "adb"}
		install -Dm644 ${../contrib/handset.service} $out/share/systemd/user/handset.service
		substituteInPlace $out/share/systemd/user/handset.service \
			--replace-fail "ExecStart=handset" "ExecStart=$out/bin/handset"
	'';

	meta = {
		inherit (manifest) description;
		homepage = "https://github.com/Dolfost/handset";
		license = lib.licenses.asl20;
		mainProgram = "handset";
		platforms = lib.platforms.linux;
	};
}
