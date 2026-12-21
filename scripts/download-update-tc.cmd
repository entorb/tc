@echo off
setlocal

set "URL=https://github.com/entorb/tc/releases/latest/download/tc-Windows-amd64.zip"
set "DEST=%USERPROFILE%\Progs"
set "ZIP=%TEMP%\tc-Windows-amd64.zip"

echo Downloading latest tc release...

if not exist "%DEST%" mkdir "%DEST%"

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
    "Invoke-WebRequest -Uri '%URL%' -OutFile '%ZIP%'"

if errorlevel 1 (
    echo ERROR: Download failed.
    exit /b 1
)

echo Extracting tc.exe...

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
    "Expand-Archive -Path '%ZIP%' -DestinationPath '%DEST%' -Force"

if errorlevel 1 (
    echo ERROR: Extraction failed.
    exit /b 1
)

echo Unblocking tc.exe...

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
    "Unblock-File -Path '%DEST%\tc.exe'"

if errorlevel 1 (
    echo ERROR: Unblock failed.
    exit /b 1
)

del "%ZIP%"

echo.
echo Successfully installed tc.exe to:
echo %DEST%\tc.exe

endlocal
