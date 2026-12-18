PREFIX  ?= $(HOME)/.local
BINDIR  ?= $(PREFIX)/bin
DATADIR ?= $(PREFIX)/share

ifeq ($(PREFIX),$(HOME)/.local)
SYSTEMD_USER_DIR ?= $(HOME)/.config/systemd/user
else
SYSTEMD_USER_DIR ?= $(PREFIX)/lib/systemd/user
endif

.PHONY: build test install install-files enable uninstall

build:
	cargo build --release

test:
	cargo test

install-files:
	install -Dm755 target/release/mullvad-tray "$(DESTDIR)$(BINDIR)/mullvad-tray"
	install -Dm644 assets/icons/mullvad-tray.png "$(DESTDIR)$(DATADIR)/icons/hicolor/256x256/apps/mullvad-tray.png"
	install -Dm644 contrib/mullvad-tray.desktop "$(DESTDIR)$(DATADIR)/applications/mullvad-tray.desktop"
	mkdir -p "$(DESTDIR)$(SYSTEMD_USER_DIR)"
	sed "s|%h/.local/bin/mullvad-tray|$(BINDIR)/mullvad-tray|g" contrib/mullvad-tray.service \
		> "$(DESTDIR)$(SYSTEMD_USER_DIR)/mullvad-tray.service"
	chmod 644 "$(DESTDIR)$(SYSTEMD_USER_DIR)/mullvad-tray.service"

install: build install-files
	-command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$(DATADIR)/icons/hicolor" 2>/dev/null || true
	-command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$(DATADIR)/applications" 2>/dev/null || true
	-command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
	systemctl --user daemon-reload
	systemctl --user enable --now mullvad-tray.service

uninstall:
	-systemctl --user disable --now mullvad-tray.service 2>/dev/null || true
	rm -f "$(BINDIR)/mullvad-tray"
	rm -f "$(DATADIR)/icons/hicolor/256x256/apps/mullvad-tray.png"
	rm -f "$(DATADIR)/applications/mullvad-tray.desktop"
	rm -f "$(SYSTEMD_USER_DIR)/mullvad-tray.service"
	-systemctl --user daemon-reload 2>/dev/null || true
	-command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$(DATADIR)/applications" 2>/dev/null || true
	-command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
