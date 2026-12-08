@echo off
rem ======================================================================
rem  Imai - Windows build: makes dist\Imai\Imai.exe and the installer
rem  dist\installer\Imai-Setup-1.2.3-x64.exe
rem  Needs: Python 3.11-3.13 (python.org), Inno Setup 6 (for the installer)
rem         winget install JRSoftware.InnoSetup
rem ======================================================================
setlocal
cd /d "%~dp0"

if defined PY (
  set PYCMD="%PY%"
) else (
  where py >nul 2>nul && (set "PYCMD=py -3") || (set "PYCMD=python")
)

if not exist ".venv-build\Scripts\python.exe" (
  echo Creating build environment...
  %PYCMD% -m venv .venv-build || goto :fail
)
call ".venv-build\Scripts\activate.bat"
python -m pip install --upgrade pip >nul
python -m pip install -r requirements-build.txt || goto :fail

echo Running tests...
python tests\test_rawfile.py || goto :fail
set QT_QPA_PLATFORM=offscreen
python tests\smoke_gui.py || goto :fail
set QT_QPA_PLATFORM=

echo Building Imai.exe ...
pyinstaller --noconfirm --clean --distpath dist --workpath build packaging\imai.spec || goto :fail

set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%ProgramFiles%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%LocalAppData%\Programs\Inno Setup 6\ISCC.exe"
if exist "%ISCC%" (
  echo Building installer...
  "%ISCC%" packaging\installer.iss || goto :fail
  echo.
  echo DONE: dist\installer\Imai-Setup-1.2.3-x64.exe
) else (
  echo.
  echo Imai.exe is ready in dist\Imai\  but Inno Setup 6 was not found,
  echo so no installer was made.  Install it with:  winget install JRSoftware.InnoSetup
  echo and run this script again.
)
exit /b 0

:fail
echo.
echo BUILD FAILED - see the messages above.
exit /b 1
