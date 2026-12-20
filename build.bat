@echo off
rem Builds pixie.exe from the latest code on GitHub: main, or another branch
rem (such as a pull request's) typed when asked or given as the first argument:
rem   build.bat                                  asks, empty = main
rem   build.bat claude/some-branch
rem Your own changes in this folder are never overwritten: it stops instead.
rem The result is target\release\pixie.exe (and pixie-indexer.exe beside it).
setlocal
cd /d "%~dp0"

where git >nul 2>nul || (echo Git is not installed. & goto :fail)
where cargo >nul 2>nul || (echo Rust is not installed: get it from https://rustup.rs & goto :fail)
git rev-parse --git-dir >nul 2>nul || (echo This folder is not the Pixie git checkout. & goto :fail)

set "BRANCH=%~1"
if not defined BRANCH set /p "BRANCH=Branch to build (empty = main): "
if not defined BRANCH set "BRANCH=main"

set "DIRTY="
for /f %%l in ('git status --porcelain --untracked-files^=no') do set "DIRTY=1"
if defined DIRTY (
  echo This folder has changes of your own:
  git status --short --untracked-files=no
  echo Commit or stash them first, so nothing is lost.
  goto :fail
)

echo.
echo === Getting %BRANCH% from GitHub ===
git fetch origin "%BRANCH%" || (echo There is no branch "%BRANCH%" on GitHub. & goto :fail)
git rev-parse -q --verify "refs/heads/%BRANCH%" >nul
if errorlevel 1 (
  git switch -c "%BRANCH%" --track "origin/%BRANCH%" || goto :fail
) else (
  git switch "%BRANCH%" || goto :fail
  git merge --ff-only "origin/%BRANCH%"
  if errorlevel 1 (
    echo Your local %BRANCH% has commits GitHub doesn't, so it wasn't updated.
    goto :fail
  )
)
git log -1 --format="Building %%h  %%s  (%%cd)" --date=format:"%%Y-%%m-%%d %%H:%%M"

echo.
echo === Building (the first build takes a few minutes) ===
cargo build --release --locked -p pixie -p pixie-indexer
if errorlevel 1 (
  echo If it says access is denied, a Pixie started from this folder is still running: quit it and run this again.
  goto :fail
)

echo.
echo Done: %CD%\target\release\pixie.exe
echo Quit the installed Pixie (and Wisp) first if you try it, so the hotkeys are free.
set "RUN="
set /p "RUN=Start it now? (Y = quit the running Pixie and start this one): "
if /i "%RUN%"=="Y" (
  "target\release\pixie.exe" --quit >nul 2>nul
  start "" "target\release\pixie.exe"
)
goto :end

:fail
echo.
echo Stopped. See the messages above.
pause
exit /b 1

:end
pause
exit /b 0
