@echo off
rem Tags a Pixie release on GitHub: type the version (1.1) and the commit.
rem Pushing the v* tag starts the Packages workflow, which makes the draft release.
rem Uses your own git login. Only adds a tag: your files and branch are not touched.
setlocal
cd /d "%~dp0"

where git >nul 2>nul || (echo Git is not installed. & goto :fail)
git rev-parse --git-dir >nul 2>nul || (echo This folder is not the Pixie git checkout. & goto :fail)

echo.
echo === Getting the latest from GitHub ===
git fetch origin --tags || goto :fail
for /f %%t in ('git describe --tags --abbrev^=0 origin/main 2^>nul') do echo Latest tag on main: %%t

:askversion
echo.
set "VER="
set /p "VER=Version (like 1.1): "
if not defined VER goto :askversion
if /i "%VER:~0,1%"=="v" set "VER=%VER:~1%"
rem 1.1 means 1.1.0.
echo %VER%| findstr /r /x "[0-9][0-9]*\.[0-9][0-9]*" >nul && set "VER=%VER%.0"
echo %VER%| findstr /r /x "[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*" >nul || (echo Use numbers like 1.1 or 1.1.2. & goto :askversion)
set "TAG=v%VER%"

git ls-remote --exit-code --tags origin "refs/tags/%TAG%" >nul 2>nul && (echo %TAG% already exists on GitHub. Pick a new version. & goto :askversion)
rem A tag only on this PC is left over from a run that never pushed it (window closed at the
rem push or the sign-in), so GitHub never built it. Remove it and tag again below.
git rev-parse -q --verify "refs/tags/%TAG%" >nul && (
  echo %TAG% is only on this PC, left from an earlier try that never reached GitHub. Removing it.
  git tag -d %TAG% >nul || goto :fail
)

:askcommit
echo.
set "COMMIT="
set /p "COMMIT=Commit (empty = latest main): "
if not defined COMMIT set "COMMIT=origin/main"
set "SHA="
for /f %%s in ('git rev-parse -q --verify "%COMMIT%^{commit}" 2^>nul') do set "SHA=%%s"
if not defined SHA (echo Commit "%COMMIT%" was not found. & goto :askcommit)

echo.
echo === Checks ===
git merge-base --is-ancestor %SHA% origin/main
if errorlevel 1 (
  echo WARNING: this commit is not on GitHub's main branch.
) else (
  echo OK: the commit is on main.
)

set "APPVER="
for /f "tokens=3" %%v in ('git show %SHA%:Cargo.toml 2^>nul ^| findstr /b /c:"version = "') do if not defined APPVER set "APPVER=%%~v"
if "%APPVER%"=="%VER%" (
  echo OK: Pixie's version in that commit is %APPVER%.
) else (
  echo STOP: Pixie says version "%APPVER%" in that commit, not %VER%.
  echo       The release build would fail. Merge the version bump to main first, then run this again.
  goto :fail
)
git cat-file -e %SHA%:docs/releases/%VER%.md 2>nul || echo NOTE: docs\releases\%VER%.md is missing, so Settings shows no notes for it.

echo.
echo === About to tag ===
echo   Tag:    %TAG%
git log -1 --format="  Commit: %%h  %%s%%n  Date:   %%cd" --date=format:"%%Y-%%m-%%d %%H:%%M" %SHA%
echo.
echo Pushing this tag starts the release build on GitHub.
set "OK="
set /p "OK=Type YES to tag and push: "
if /i not "%OK%"=="YES" (echo Nothing was done. & goto :end)

git tag %TAG% %SHA% || goto :fail
git push origin "refs/tags/%TAG%"
if errorlevel 1 (
  git tag -d %TAG% >nul
  echo The push failed, so the local tag was removed again.
  goto :fail
)

echo.
echo Done: %TAG% is on GitHub.
echo The build is running here: https://github.com/Nukvah/Pixie/actions/workflows/package.yml
echo When it finishes, publish the draft: https://github.com/Nukvah/Pixie/releases
goto :end

:fail
echo.
echo Stopped. See the messages above.
pause
exit /b 1

:end
pause
exit /b 0
