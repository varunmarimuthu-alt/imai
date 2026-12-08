@echo off
rem ======================================================================
rem  Imai - ONE-CLICK installer maker for Windows 10/11
rem  Double-click this file. It will:
rem    1. install Python 3.12 and Inno Setup 6 if they are missing (via winget)
rem    2. build Imai.exe
rem    3. build the GUI installer  dist\installer\Imai-Setup-1.0.0-x64.exe
rem  Needs an internet connection the first time (about 5-10 minutes).
rem ======================================================================
setlocal
cd /d "%~dp0"
title Imai - building the installer

where winget >nul 2>nul
if errorlevel 1 (
  echo winget was not found. Install "App Installer" from the Microsoft Store, then run this again.
  pause & exit /b 1
)

rem ---- Python -----------------------------------------------------------
set "PYEXE="
for %%P in ("%LocalAppData%\Programs\Python\Python312\python.exe" "%ProgramFiles%\Python312\python.exe" "%LocalAppData%\Programs\Python\Python313\python.exe" "%ProgramFiles%\Python313\python.exe" "%LocalAppData%\Programs\Python\Python311\python.exe") do (
  if not defined PYEXE if exist %%P set "PYEXE=%%~P"
)
if not defined PYEXE (
  echo [1/3] Installing Python 3.12 ...
  winget install -e --id Python.Python.3.12 --scope user --silent --accept-package-agreements --accept-source-agreements
  if exist "%LocalAppData%\Programs\Python\Python312\python.exe" set "PYEXE=%LocalAppData%\Programs\Python\Python312\python.exe"
)
if not defined PYEXE (
  echo Could not install Python automatically. Install Python 3.12 from python.org and run this again.
  pause & exit /b 1
)
echo Using Python: %PYEXE%

rem ---- Inno Setup -------------------------------------------------------
set "ISCC="
for %%I in ("%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" "%ProgramFiles%\Inno Setup 6\ISCC.exe" "%LocalAppData%\Programs\Inno Setup 6\ISCC.exe") do (
  if not defined ISCC if exist %%I set "ISCC=%%~I"
)
if not defined ISCC (
  echo [2/3] Installing Inno Setup 6 ...
  winget install -e --id JRSoftware.InnoSetup --silent --accept-package-agreements --accept-source-agreements
)

rem ---- Build ------------------------------------------------------------
echo [3/3] Building Imai ...
set "PY=%PYEXE%"
call build_windows.bat
if errorlevel 1 ( pause & exit /b 1 )

if exist "dist\installer\Imai-Setup-1.0.0-x64.exe" (
  echo.
  echo  ============================================================
  echo   SUCCESS:  dist\installer\Imai-Setup-1.0.0-x64.exe
  echo  ============================================================
  explorer "dist\installer"
)
pause
