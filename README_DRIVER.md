# OpenA2DP Kernel Driver v0.3 — Збірка та встановлення

Розпакуйте вміст цього архіву в корінь вашого проєкту `D:\projects\Open-A2DP\` (замінивши теку `driver/`).

## Збірка та тестовий підпис (одна команда)

Відкрийте **PowerShell від імені Адміністратора** у `D:\projects\Open-A2DP\driver` і запустіть:

```powershell
Set-ExecutionPolicy -Scope Process Bypass
.\build_and_sign.ps1
```

Скрипт автоматично:
1. Знайде `MSBuild.exe` (VS 2022) і збере `build\x64\Release\OpenA2dp.sys`.
2. Згенерує каталог `OpenA2dp.cat` через `inf2cat`.
3. Створить локальний тестовий сертифікат `CN=OpenA2DP Test Driver` і додасть його в `Root` та `TrustedPublisher`.
4. Підпише `OpenA2dp.sys` та `OpenA2dp.cat` через `signtool`.

## Встановлення на ACCENTUM Plus (Test Signing Mode)

1. Переконайтеся, що `bcdedit /set testsigning on` виконано (після вимкнення Secure Boot у BIOS) і ПК перезавантажено.
2. Додайте драйвер у Driver Store:
   ```powershell
   pnputil /add-driver .\build\x64\Release\OpenA2dp.inf
   ```
3. Відкрийте **Диспетчер пристроїв (Device Manager)** → *Sound, video and game controllers* → правий клік на **ACCENTUM Plus** → *Update driver* → *Browse my computer* → *Let me pick from a list* → оберіть **OpenA2DP Bluetooth Audio Driver**.
4. Щоб будь-коли повернути стандартний драйвер Windows — тим самим шляхом оберіть *Microsoft Bluetooth A2dp Source*.
