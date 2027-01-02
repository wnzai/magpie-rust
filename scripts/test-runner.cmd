@echo off
set "folder=%~dp1"
if /i "%folder:~-5%"=="deps\" goto test
if /i "%folder:~-4%"=="out\" goto test
goto normal
:test
python -I "%~dp0test_sandbox.py" --harness %*
exit /b %errorlevel%
:normal
%*
