PREFIX ?= /usr
DESTDIR ?=
CARGO ?= cargo
APP_ID := io.github.foundryosss.IsoForge

.PHONY: build test install uninstall

build:
	$(CARGO) build --release -p isoforge-cli
	$(CARGO) build --release -p isoforge-gui

test:
	$(CARGO) test -p isoforge-core -p isoforge-cli

install: build
	install -Dm755 target/release/isoforge $(DESTDIR)$(PREFIX)/bin/isoforge
	install -Dm755 target/release/isoforge-gui $(DESTDIR)$(PREFIX)/bin/isoforge-gui
	install -Dm644 data/$(APP_ID).desktop $(DESTDIR)$(PREFIX)/share/applications/$(APP_ID).desktop
	install -Dm644 data/icons/$(APP_ID).svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(APP_ID).svg
	install -Dm644 data/io.github.foundryosss.isoforge.policy $(DESTDIR)$(PREFIX)/share/polkit-1/actions/io.github.foundryosss.isoforge.policy

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/isoforge $(DESTDIR)$(PREFIX)/bin/isoforge-gui
	rm -f $(DESTDIR)$(PREFIX)/share/applications/$(APP_ID).desktop
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(APP_ID).svg
	rm -f $(DESTDIR)$(PREFIX)/share/polkit-1/actions/io.github.foundryosss.isoforge.policy
