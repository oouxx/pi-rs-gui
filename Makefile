SHELL := /bin/bash
CARGO ?= cargo
TARGET ?= $(shell rustc -vV | sed -n 's/^host: //p')
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
REPO ?= oouxx/pi-rs-gui
TAG ?= v$(VERSION)
ARTIFACTS ?= artifacts
PREFIX ?= $(HOME)/.local
DESTDIR ?=
APPS_DIR ?=

UNAME_S := $(shell uname -s)

ifeq ($(TARGET),aarch64-apple-darwin)
MAC_ARCH := aarch64
else
MAC_ARCH := x64
endif

ifeq ($(TARGET),aarch64-unknown-linux-gnu)
LINUX_ARCH := aarch64
else
LINUX_ARCH := amd64
endif

ifneq ($(findstring aarch64,$(TARGET)),)
WIN_ARCH := arm64
WIN_ARCH_ALLOWED := arm64
else
WIN_ARCH := x64
WIN_ARCH_ALLOWED := x64compatible
endif

ifeq ($(OS),Windows_NT)
PACKAGE_TARGET := package-windows
INSTALL_TARGET := install-windows
else ifeq ($(UNAME_S),Darwin)
PACKAGE_TARGET := package-macos
INSTALL_TARGET := install-macos
else ifeq ($(UNAME_S),Linux)
PACKAGE_TARGET := package-linux
INSTALL_TARGET := install-linux
else
PACKAGE_TARGET :=
INSTALL_TARGET :=
endif

WIN_SCRIPT = $$version = "$(VERSION)"; $$root = (Get-Location).Path; $$iscc = Join-Path $${env:ProgramFiles(x86)} "Inno Setup 6\\ISCC.exe"; if (-not (Test-Path $$iscc)) { $$iscc = Join-Path $$env:ProgramFiles "Inno Setup 6\\ISCC.exe" }; & $$iscc "/DAppVersion=$$version" "/DSourceExe=$$root\\target\\$(TARGET)\\release\\pi-rs-gui.exe" "/DSourceIcon=$$root\\icons\\icon.ico" "/DOutputDir=$$root\\dist" "/DArchSuffix=$(WIN_ARCH)" "/DArchAllowed=$(WIN_ARCH_ALLOWED)" "/DArchInstall=$(WIN_ARCH_ALLOWED)" "$$root\\packaging\\windows.iss"; if ($$LASTEXITCODE -ne 0) { exit $$LASTEXITCODE }

.DEFAULT_GOAL := help

.PHONY: help build run test check check-tokens driver clean package install package-macos package-linux package-windows install-macos install-linux install-windows latest

help:
	@printf '%s\n' \
		'build            构建 release 二进制' \
		'run              运行应用' \
		'test             运行测试' \
		'check            cargo check --locked + 颜色 token 检查' \
		'check-tokens     禁止 src/theme.rs 之外出现裸色值' \
		'driver           启用 GPUI Kit driver 运行' \
		'package          当前平台的发布包' \
		'install          编译并安装应用' \
		'package-macos    macOS 应用包' \
		'package-linux    Linux 便携包' \
		'package-windows  Windows 安装包（需 Inno Setup）' \
		'install-macos    安装 macOS 应用到 /Applications 或 ~/Applications' \
		'install-linux    安装 Linux 应用到 ~/.local' \
		'install-windows  编译并静默安装 Windows 安装包' \
		'latest           生成 latest.json 与 SHA256SUMS' \
		'clean            清理构建产物'

build:
	$(CARGO) build --release --locked

run:
	$(CARGO) run

test:
	$(CARGO) test --bin pi-rs-gui

check: check-tokens
	$(CARGO) check --locked

check-tokens:
	@bad=$$(grep -rnE '(rgb|rgba|hsla)\(|gpui::(black|white)\(|color\(0x' src --include='*.rs' \
		| grep -v '^src/theme.rs' \
		| grep -v '^src/ui/terminal.rs' \
		| grep -v 'transparent_black' || true); \
	if [ -n "$$bad" ]; then \
		echo "raw colours outside src/theme.rs (use the theme's semantic tokens):"; \
		echo "$$bad"; \
		exit 1; \
	fi

driver:
	$(CARGO) run --features driver

package: $(PACKAGE_TARGET)

package-macos:
	$(CARGO) build --release --locked --target $(TARGET)
	bash packaging/package-macos.sh $(MAC_ARCH) $(TARGET)

package-linux:
	$(CARGO) build --release --locked --target $(TARGET)
	bash packaging/package-linux.sh $(LINUX_ARCH) $(TARGET)

package-windows:
	$(CARGO) build --release --locked --target $(TARGET)
	powershell -NoProfile -Command '$(WIN_SCRIPT)'

ifeq ($(INSTALL_TARGET),)
install:
	@echo "Unsupported operating system: $(UNAME_S)"
	@exit 1
else
install: $(INSTALL_TARGET)
endif

install-macos: package-macos
	@dest="$(APPS_DIR)"; \
	if [ -z "$$dest" ]; then \
		if [ -w /Applications ]; then dest="/Applications"; else dest="$(HOME)/Applications"; fi; \
	fi; \
	mkdir -p "$$dest"; \
	rm -rf "$$dest/pi-rs-gui.app"; \
	cp -R "dist/pi-rs-gui.app" "$$dest/pi-rs-gui.app"; \
	echo "Installed $$dest/pi-rs-gui.app"

install-linux: package-linux
	@stage="dist/pi-rs-gui-$(VERSION)-$(LINUX_ARCH)"; \
	bindir="$(DESTDIR)$(PREFIX)/bin"; \
	datadir="$(DESTDIR)$(PREFIX)/share"; \
	install -d "$$bindir" "$$datadir/applications" "$$datadir/icons/hicolor/256x256/apps"; \
	install -m 755 "$$stage/pi-rs-gui" "$$bindir/pi-rs-gui"; \
	install -m 644 "$$stage/share/icons/hicolor/256x256/apps/pi-rs-gui.png" "$$datadir/icons/hicolor/256x256/apps/pi-rs-gui.png"; \
	sed "s|^Exec=.*|Exec=$(PREFIX)/bin/pi-rs-gui|" "$$stage/share/applications/pi-rs-gui.desktop" > "$$datadir/applications/pi-rs-gui.desktop"; \
	echo "Installed pi-rs-gui to $$bindir"

install-windows: package-windows
	powershell -NoProfile -Command '$$setup = Get-ChildItem "dist\\*setup.exe" | Select-Object -First 1; if (-not $$setup) { exit 1 }; Start-Process -FilePath $$setup.FullName -ArgumentList "/SILENT","/SUPPRESSMSGBOXES","/NORESTART","/CLOSEAPPLICATIONS" -Wait'

latest:
	GITHUB_REPOSITORY=$(REPO) GITHUB_REF_NAME=$(TAG) ARTIFACTS_DIR=$(ARTIFACTS) python3 packaging/generate_latest.py

clean:
	$(CARGO) clean
	rm -rf dist
