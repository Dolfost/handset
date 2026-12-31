# NixOS module for handset: the package, the daemon as a user service and
# /etc/handset/config.toml. Import `handset.nixosModules.default` and set
# `programs.handset.enable = true;`.
self:
{ config, lib, pkgs, ... }:

let
	cfg = config.programs.handset;
	toml = pkgs.formats.toml { };
	configFile = toml.generate "handset.toml" cfg.settings;
	inherit (lib) mkEnableOption mkIf mkOption types;
in
{
	options.programs.handset = {
		enable = mkEnableOption "handset, an Android phone as a webcam and a microphone";

		package = mkOption {
			type = types.package;
			default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
			defaultText = lib.literalExpression "handset.packages.\${pkgs.stdenv.hostPlatform.system}.default";
			description = "The handset package. It is also added to the system packages.";
		};

		settings = mkOption {
			type = toml.type;
			default = { };
			example = {
				device.address = "phone";
				camera = {
					orientation = "portrait";
					size = "1920x1080";
				};
			};
			description = ''
				/etc/handset/config.toml, which a user's
				~/.config/handset/config.toml replaces. The keys are in
				https://github.com/Dolfost/handset/blob/main/contrib/config.toml.
			'';
		};

		loopback = {
			enable = mkOption {
				type = types.bool;
				default = true;
				description = ''
					Load v4l2loopback with one device for the camera. Turn it off
					when the module is loaded elsewhere in the config, since all of
					its devices have to be given on one modprobe line, and point
					`settings.camera.sink` or `settings.camera.label` at the device
					made there.
				'';
			};
			videoNr = mkOption {
				type = types.int;
				default = 11;
				description = "N in the /dev/videoN the camera appears as.";
			};
			label = mkOption {
				type = types.str;
				default = "Phone Camera";
				description = "The name applications show for the camera.";
			};
		};
	};

	config = mkIf cfg.enable {
		environment.systemPackages = [ cfg.package ];
		environment.etc."handset/config.toml" = mkIf (cfg.settings != { }) { source = configFile; };

		# The daemon, for every user with a graphical session. It idles until
		# a stream is turned on.
		systemd.user.services.handset = {
			description = "handset, the phone as a webcam and a microphone";
			documentation = [ "https://github.com/Dolfost/handset" ];
			after = [ "pipewire.service" ];
			wantedBy = [ "default.target" ];
			restartTriggers = lib.optional (cfg.settings != { }) configFile;
			serviceConfig = {
				ExecStart = "${lib.getExe cfg.package} daemon";
				Restart = "on-failure";
				RestartSec = 5;
			};
		};

		boot = mkIf cfg.loopback.enable {
			extraModulePackages = [ config.boot.kernelPackages.v4l2loopback ];
			kernelModules = [ "v4l2loopback" ];
			# exclusive_caps makes the device a capture device only while it is
			# fed, which is what browsers need to list it.
			extraModprobeConfig = ''
				options v4l2loopback devices=1 video_nr=${toString cfg.loopback.videoNr} card_label="${cfg.loopback.label}" exclusive_caps=1
			'';
		};
		programs.handset.settings.camera.label = mkIf cfg.loopback.enable (lib.mkDefault cfg.loopback.label);
	};
}
