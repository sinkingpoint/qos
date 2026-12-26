KERNEL_RELEASE := $(shell uname -r)

# Build profile for the OS binaries: debug (default) or release.
PROFILE ?= debug
CARGO_PROFILE_FLAG := $(if $(filter release,$(PROFILE)),--release,)

# The assemble-fs configs point at debug binaries; these copies point at $(PROFILE).
CONFIG_DIR := ./target/configs/$(PROFILE)

.PHONY: build
build:
	cargo build --target=x86_64-unknown-linux-musl $(CARGO_PROFILE_FLAG)

.PHONY: initramfs
initramfs: build
	mkdir -p $(CONFIG_DIR)
	sed 's#/debug/#/$(PROFILE)/#' ./assemble-fs/initramfs-config.yaml > $(CONFIG_DIR)/initramfs-config.yaml
	cargo run -p assemble-fs -- --kernel-release $(KERNEL_RELEASE) --config $(CONFIG_DIR)/initramfs-config.yaml

.PHONY: rootfs
rootfs: build
	mkdir -p $(CONFIG_DIR)
	sed 's#/debug/#/$(PROFILE)/#' ./assemble-fs/rootfs-config.yaml > $(CONFIG_DIR)/rootfs-config.yaml
	cargo run -p assemble-fs -- --kernel-release $(KERNEL_RELEASE) --config $(CONFIG_DIR)/rootfs-config.yaml

.PHONY: release
release:
	$(MAKE) PROFILE=release initramfs rootfs

.PHONY: run-release
run-release:
	$(MAKE) PROFILE=release run

.PHONY: run
run: initramfs rootfs
	qemu-system-x86_64 \
		-m 2G \
		-kernel /boot/vmlinuz-$(KERNEL_RELEASE) \
		-initrd ./target/initramfs.cpio \
		-display gtk,grab-on-hover=on \
		-device virtio-vga \
		-append "root=/dev/sda" \
		-drive format=raw,file=./target/filesystem.ext4 \
		-netdev user,id=net0,dhcpstart=10.0.2.15 \
		-device e1000,netdev=net0,mac=00:12:34:56:78:9b \
		-object filter-dump,id=f1,netdev=net0,file=./target/dhcp.pcap \
		--enable-kvm
