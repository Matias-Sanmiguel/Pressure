#!/usr/bin/env bash
set -e

# PRESSURE — installer for Linux and macOS
# Run with:  bash install.sh
# Uninstall: bash install.sh --uninstall

BINARY_NAME="pressure"
APP_NAME="PRESSURE"

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; NC='\033[0m'
ok()   { echo -e "${GREEN}[OK]${NC} $1"; }
info() { echo -e "${YELLOW}[..] $1${NC}"; }
err()  { echo -e "${RED}[!!] $1${NC}"; exit 1; }

detect_os() {
    case "$(uname -s)" in
        Linux*)  echo "linux"  ;;
        Darwin*) echo "macos"  ;;
        *)       err "Sistema no soportado: $(uname -s)" ;;
    esac
}

check_deps() {
    if ! command -v cargo &>/dev/null; then
        err "Rust no está instalado. Instalalo desde https://rustup.rs y volvé a correr este script."
    fi
    if ! command -v ffmpeg &>/dev/null; then
        echo ""
        echo -e "${YELLOW}Advertencia: ffmpeg no encontrado en PATH.${NC}"
        if [ "$OS" = "linux" ]; then
            echo "  Ubuntu/Debian:  sudo apt install ffmpeg"
            echo "  Arch:           sudo pacman -S ffmpeg"
            echo "  Fedora:         sudo dnf install ffmpeg"
        elif [ "$OS" = "macos" ]; then
            echo "  Homebrew:  brew install ffmpeg"
        fi
        echo ""
        read -rp "¿Continuar de todas formas? [s/N] " resp
        [[ "$resp" =~ ^[sS]$ ]] || exit 0
    fi
}

build() {
    info "Compilando PRESSURE (esto puede tardar 2-3 minutos la primera vez)..."
    cargo build --release 2>&1 | grep -E "^(   Compiling pressure|error|warning: unused)" || true
    cargo build --release --quiet
    ok "Compilación exitosa"
}

install_linux() {
    LOCAL_BIN="$HOME/.local/bin"
    DESKTOP_DIR="$HOME/.local/share/applications"
    ICON_DIR="$HOME/.local/share/icons/hicolor/128x128/apps"

    mkdir -p "$LOCAL_BIN" "$DESKTOP_DIR" "$ICON_DIR"

    cp "target/release/$BINARY_NAME" "$LOCAL_BIN/$BINARY_NAME"
    chmod +x "$LOCAL_BIN/$BINARY_NAME"
    ok "Binario instalado en $LOCAL_BIN/$BINARY_NAME"

    cat > "$DESKTOP_DIR/pressure.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=PRESSURE
GenericName=Compresor de video
Comment=Comprime videos con NVENC o libx264
Exec=$LOCAL_BIN/pressure %F
Terminal=false
Categories=AudioVideo;Video;
MimeType=video/mp4;video/x-matroska;video/quicktime;video/x-msvideo;video/webm;video/x-flv;video/x-ms-wmv;video/mp2t;
Keywords=video;compress;compression;h264;
StartupNotify=true
EOF

    chmod +x "$DESKTOP_DIR/pressure.desktop"
    ok "Entrada de menú instalada"

    # Register MIME associations
    if command -v update-desktop-database &>/dev/null; then
        update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
    fi
    if command -v xdg-mime &>/dev/null; then
        for mime in video/mp4 video/x-matroska video/quicktime video/x-msvideo video/webm; do
            xdg-mime default pressure.desktop "$mime" 2>/dev/null || true
        done
    fi

    echo ""
    echo -e "${GREEN}✓ PRESSURE instalado.${NC}"
    echo "  Iniciá desde el menú de aplicaciones o con:  pressure"
    echo "  Para actualizarlo: bash install.sh"
}

install_macos() {
    APP_DIR="/Applications/PRESSURE.app"
    CONTENTS="$APP_DIR/Contents"
    MACOS_DIR="$CONTENTS/MacOS"
    RESOURCES_DIR="$CONTENTS/Resources"

    info "Creando bundle PRESSURE.app..."
    rm -rf "$APP_DIR"
    mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"

    cp "target/release/$BINARY_NAME" "$MACOS_DIR/$BINARY_NAME"
    chmod +x "$MACOS_DIR/$BINARY_NAME"

    cat > "$CONTENTS/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>pressure</string>
    <key>CFBundleIdentifier</key>
    <string>com.pressure.app</string>
    <key>CFBundleName</key>
    <string>PRESSURE</string>
    <key>CFBundleDisplayName</key>
    <string>PRESSURE</string>
    <key>CFBundleVersion</key>
    <string>0.1.0</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleSignature</key>
    <string>????</string>
    <key>LSMinimumSystemVersion</key>
    <string>10.14</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.video</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Video</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.mpeg-4</string>
                <string>org.matroska.mkv</string>
                <string>com.apple.quicktime-movie</string>
                <string>public.avi</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
EOF

    ok "Bundle creado en /Applications/PRESSURE.app"

    # Quitar quarantine si está presente
    xattr -dr com.apple.quarantine "$APP_DIR" 2>/dev/null || true

    echo ""
    echo -e "${GREEN}✓ PRESSURE instalado en /Applications.${NC}"
    echo "  Abrilo desde Finder o con:  open /Applications/PRESSURE.app"
    echo "  Para actualizarlo: bash install.sh"
}

uninstall_linux() {
    rm -f "$HOME/.local/bin/pressure"
    rm -f "$HOME/.local/share/applications/pressure.desktop"
    update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
    ok "PRESSURE desinstalado"
}

uninstall_macos() {
    rm -rf "/Applications/PRESSURE.app"
    ok "PRESSURE desinstalado"
}

# ── main ──────────────────────────────────────────────────────────────────────

OS=$(detect_os)

if [[ "${1:-}" == "--uninstall" ]]; then
    [ "$OS" = "linux" ] && uninstall_linux
    [ "$OS" = "macos" ] && uninstall_macos
    exit 0
fi

echo ""
echo "  ██████╗ ██████╗ ███████╗███████╗███████╗██╗   ██╗██████╗ ███████╗"
echo "  ██╔══██╗██╔══██╗██╔════╝██╔════╝██╔════╝██║   ██║██╔══██╗██╔════╝"
echo "  ██████╔╝██████╔╝█████╗  ███████╗███████╗██║   ██║██████╔╝█████╗  "
echo "  ██╔═══╝ ██╔══██╗██╔══╝  ╚════██║╚════██║██║   ██║██╔══██╗██╔══╝  "
echo "  ██║     ██║  ██║███████╗███████║███████║╚██████╔╝██║  ██║███████╗ "
echo "  ╚═╝     ╚═╝  ╚═╝╚══════╝╚══════╝╚══════╝ ╚═════╝ ╚═╝  ╚═╝╚══════╝"
echo ""

check_deps
build

[ "$OS" = "linux" ] && install_linux
[ "$OS" = "macos" ] && install_macos
