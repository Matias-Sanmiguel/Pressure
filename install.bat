@echo off
setlocal EnableDelayedExpansion
set MODE=install
set ACTION=Instalando
if /i "%~1"=="--update" (
    set MODE=update
    set ACTION=Actualizando
)
title PRESSURE - %ACTION%
set EMBED_FFMPEG=0
set FFMPEG_URL=https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip

echo.
echo   PRESSURE - %ACTION%
echo   =====================
echo.

REM ── Check Rust ───────────────────────────────────────────────────────────────
where cargo >nul 2>&1
if errorlevel 1 (
    echo [!!] Rust no esta instalado.
    echo      Descargalo desde: https://rustup.rs
    echo      Instala rustup-init.exe y vuelve a correr este script.
    echo.
    start https://rustup.rs
    pause
    exit /b 1
)

REM ── Check ffmpeg ─────────────────────────────────────────────────────────────
set FFMPEG_MISSING=
where ffmpeg >nul 2>&1
if errorlevel 1 set FFMPEG_MISSING=1
where ffprobe >nul 2>&1
if errorlevel 1 set FFMPEG_MISSING=1
if defined FFMPEG_MISSING (
    echo [!!] ffmpeg/ffprobe no encontrados en PATH.
    echo      Opciones de instalacion:
    echo        1. winget install ffmpeg
    echo        2. Descargar desde https://www.gyan.dev/ffmpeg/builds/
    echo           y extraer ffmpeg.exe en la misma carpeta que pressure.exe
    echo.
    set /p CONT="Descargar ffmpeg y dejarlo embebido? [s/N]: "
    if /i "!CONT!"=="s" (
        set EMBED_FFMPEG=1
    ) else (
        set /p CONT2="Continuar de todas formas? [s/N]: "
        if /i not "!CONT2!"=="s" exit /b 0
    )
    echo.
)

REM ── Build ────────────────────────────────────────────────────────────────────
echo [..] Compilando PRESSURE (puede tardar 2-3 minutos la primera vez)...
echo.
cargo build --release
if errorlevel 1 (
    echo.
    echo [!!] Error durante la compilacion. Revisa los mensajes arriba.
    pause
    exit /b 1
)
echo.
echo [OK] Compilacion exitosa.
echo.

REM ── Install ──────────────────────────────────────────────────────────────────
set INSTALL_DIR=%LOCALAPPDATA%\Programs\pressure
echo [..] %ACTION% en %INSTALL_DIR%...

if not exist "%INSTALL_DIR%" mkdir "%INSTALL_DIR%"
copy /y "target\release\pressure.exe" "%INSTALL_DIR%\pressure.exe" >nul
echo [OK] Binario copiado.

REM ── Embed ffmpeg ──────────────────────────────────────────────────────────────
if "!EMBED_FFMPEG!"=="1" (
    echo [..] Descargando ffmpeg embebido...
    set "TMP_DIR=%TEMP%\pressure_ffmpeg"
    powershell -NoProfile -Command ^
      "$ProgressPreference='SilentlyContinue';" ^
      "Remove-Item -Recurse -Force -ErrorAction SilentlyContinue '%TMP_DIR%';" ^
      "New-Item -ItemType Directory -Path '%TMP_DIR%' | Out-Null;" ^
      "Invoke-WebRequest -Uri '%FFMPEG_URL%' -OutFile '%TMP_DIR%\\ffmpeg.zip';" ^
      "Expand-Archive -Path '%TMP_DIR%\\ffmpeg.zip' -DestinationPath '%TMP_DIR%\\ffmpeg' -Force;" ^
      "$ffmpeg = Get-ChildItem '%TMP_DIR%\\ffmpeg' -Recurse -Filter ffmpeg.exe | Select-Object -First 1;" ^
      "$ffprobe = Get-ChildItem '%TMP_DIR%\\ffmpeg' -Recurse -Filter ffprobe.exe | Select-Object -First 1;" ^
      "Copy-Item $ffmpeg.FullName '%INSTALL_DIR%\\ffmpeg.exe' -Force;" ^
      "Copy-Item $ffprobe.FullName '%INSTALL_DIR%\\ffprobe.exe' -Force;" ^
      "Remove-Item -Recurse -Force '%TMP_DIR%';"
    if errorlevel 1 (
        echo [!!] No se pudo descargar ffmpeg. Instalalo manualmente o agregalo a PATH.
    ) else (
        echo [OK] FFmpeg embebido en %INSTALL_DIR%.
    )
    echo.
)

REM ── Add to user PATH ─────────────────────────────────────────────────────────
reg query "HKCU\Environment" /v Path 2>nul | find "%INSTALL_DIR%" >nul 2>&1
if errorlevel 1 (
    for /f "tokens=3*" %%A in ('reg query "HKCU\Environment" /v Path 2^>nul') do set "CURRENT_PATH=%%A %%B"
    if "!CURRENT_PATH!"==" " set "CURRENT_PATH="
    reg add "HKCU\Environment" /v Path /t REG_EXPAND_SZ /d "!CURRENT_PATH!;%INSTALL_DIR%" /f >nul
    echo [OK] Agregado a PATH de usuario.
)

REM ── Desktop shortcut ─────────────────────────────────────────────────────────
set SHORTCUT=%USERPROFILE%\Desktop\PRESSURE.lnk
powershell -NoProfile -Command ^
  "$ws = New-Object -ComObject WScript.Shell; ^
   $s = $ws.CreateShortcut('%SHORTCUT%'); ^
   $s.TargetPath = '%INSTALL_DIR%\pressure.exe'; ^
   $s.WorkingDirectory = '%INSTALL_DIR%'; ^
   $s.Description = 'PRESSURE - Compresor de video'; ^
   $s.Save()"
if not errorlevel 1 (
    echo [OK] Acceso directo creado en el escritorio.
)

REM ── Start menu ───────────────────────────────────────────────────────────────
set STARTMENU=%APPDATA%\Microsoft\Windows\Start Menu\Programs\PRESSURE.lnk
powershell -NoProfile -Command ^
  "$ws = New-Object -ComObject WScript.Shell; ^
   $s = $ws.CreateShortcut('%STARTMENU%'); ^
   $s.TargetPath = '%INSTALL_DIR%\pressure.exe'; ^
   $s.WorkingDirectory = '%INSTALL_DIR%'; ^
   $s.Description = 'PRESSURE - Compresor de video'; ^
   $s.Save()"
if not errorlevel 1 (
    echo [OK] Acceso directo en menu inicio.
)

REM ── Done ─────────────────────────────────────────────────────────────────────
echo.
if "%MODE%"=="update" (
    echo  PRESSURE actualizado correctamente.
) else (
    echo  PRESSURE instalado correctamente.
)
echo  Abrilo desde el escritorio, menu inicio, o con:  pressure
echo  Para el menu contextual: abri PRESSURE ^> Configuracion ^> Registrar
echo.
pause
