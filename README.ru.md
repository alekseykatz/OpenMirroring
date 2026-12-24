<p align="center">
  <img src="docs/icon.png#gh-light-mode-only" width="128" height="128" alt="openmirroring">
  <img src="docs/icon-white.png#gh-dark-mode-only" width="128" height="128" alt="openmirroring">
</p>

<h1 align="center">OpenMirroring</h1>

<p align="center">
  управление твоим айфоном на windows. open source аналог iphone mirroring от apple, без airplay
</p>

<p align="center">
  <a href="../../releases/latest"><img src="docs/download-dark.ru.svg" alt="скачать openmirroring 1.2.1"></a>
</p>

<p align="center">
  <a href="#установка">установка</a> · <a href="#сравнение">сравнение</a> · <a href="#клавиши">клавиши</a> · <a href="#помощь">помощь</a> · <a href="#сборка">сборка</a> · <a href="README.md">english</a>
</p>

<p align="center">
  <a href="../../actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/alekseykatz/OpenMirroring/ci.yml?branch=main&label=ci&logo=github&color=111111&labelColor=2b2b2e" alt="ci"></a>
  <a href="../../releases/latest"><img src="https://img.shields.io/github/v/release/alekseykatz/OpenMirroring?label=%D1%80%D0%B5%D0%BB%D0%B8%D0%B7&color=111111&labelColor=2b2b2e" alt="релиз"></a>
  <img src="https://img.shields.io/badge/ios-27%2B-111111?labelColor=2b2b2e" alt="ios 27 или новее">
  <img src="https://img.shields.io/badge/rust-v1.100.1-111111?labelColor=2b2b2e" alt="rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/%D0%BB%D0%B8%D1%86%D0%B5%D0%BD%D0%B7%D0%B8%D1%8F-gpl--3.0-111111?labelColor=2b2b2e" alt="gpl-3.0"></a>
</p>

---

![подключи, создай пару, пользуйся](docs/screenshot.ru.png)

## что внутри

### экран и звук

- окно в форме твоей модели айфона, тянешь за край и меняешь размер
- полный экран и режим поверх всех окон
- видео декодирует видеокарта, а если она не подходит, процессор
- экран самого айфона можно погасить, пока пользуешься им с компьютера

### мышь и клавиатура

- касания и свайпы левой кнопкой, прокрутка колесом, масштаб через ctrl + колесо
- кнопки на рамке тоже работают: громкость, блокировка, беззвучный режим или кнопка действия
- печатаешь на айфоне с компьютера, язык меняется вслед за windows
- жмёшь f4, пишешь название, и приложение открывается на айфоне

### буфер обмена и файлы

- текст и картинки сами копируются в обе стороны
- то, что менеджер паролей пометил как личное, остаётся на компьютере
- бросаешь файлы в окно, и они вставляются на айфоне, до 200 мб за раз
- вытягиваешь снимок из «фото» или файл из «файлов» на рабочий стол или в открытую папку

### снимки и запись

- снимок экрана сразу попадает в буфер обмена
- запись можно ставить на паузу, сохраняется в mp4
- обводишь мышью любой текст, даже на картинке, и он копируется

### оформление

- светлая и тёмная тема вслед за windows
- русский и английский
- один exe, всё нужное внутри, ставить ничего не надо, новая версия ставится в один клик

полный список по версиям лежит в [релизах](../../releases).

## сравнение

| | openmirroring | apple iphone mirroring | microsoft phone link |
| --- | :---: | :---: | :---: |
| компьютер | windows 10 / 11 | mac с macos 15+ | windows 10 / 11 |
| видеть экран айфона и управлять им | ✓ | ✓ | – |
| пользоваться айфоном в руке в то же время | ✓ | – | ✓ |
| уведомления айфона на компьютере | ты видишь их на экране | ✓ | ✓ |
| звонки на компьютере | – | в других приложениях mac | ✓ |
| работает в ес | ✓ | – | ✓ |
| что нужно на айфоне | ios 27+, режим разработчика, один раз создать пару | ios 18+, тот же аккаунт apple, bluetooth, телефон заблокирован и рядом | ios 16+, bluetooth |

## приватность

| что | где |
| --- | --- |
| экран и звук айфона | идут сразу на твой компьютер по wi-fi, без облака |
| записи экрана | на твоём компьютере, в папке «видео» → openmirroring |
| настройки, журнал и ключи пары | на твоём компьютере, в `%LOCALAPPDATA%\OpenMirroring` |

программа ничего не собирает, своего сервера у неё нет. интернет нужен только для двух вещей: чтобы подготовить айфон, она скачивает образ разработчика apple [с github](https://github.com/doronz88/DeveloperDiskImage) и получает для него подпись у apple, а раз в день спрашивает у github, нет ли новой версии. о тебе и айфоне она там ничего не сообщает. чтобы выключить ежедневную проверку, поставь "updates": false в `%LOCALAPPDATA%\OpenMirroring\viewer.json`.

никому не отправляй папку `phone`: в ней ключ от твоего айфона.

## установка

нужны windows 10 или 11 x64, айфон с ios 27 или новее и wi-fi, которому доверяешь. на ios 26 и старее не работает.

1. скачай `exe` из [последнего релиза](../../releases/latest), ставить ничего не надо
2. подключи айфон и компьютер к одному wi-fi
3. на айфоне включи **Настройки → Конфиденциальность и безопасность → Режим разработчика**
4. запусти openmirroring и нажми **«Создать пару»**
5. на айфоне открой **Настройки → Разработчик → Paired Computers** (или **Paired Macs**), выбери **OpenMirroring** и введи код из окна

пара создаётся один раз, дальше айфон подключается сам. если спросит брандмауэр windows, разреши доступ к сети.

windows может предупредить о неизвестном издателе: у файла нет платной подписи. его sha-256 лежит рядом, в `SHA256SUMS.txt`. чтобы удалить программу, выбери «удалить программу…» в меню по правой кнопке: она удалит себя, пару, настройки и ярлыки, записи останутся.

## клавиши

| действие | клавиши |
| --- | --- |
| домой | <kbd>Esc</kbd> |
| найти приложение | <kbd>F4</kbd> |
| открытые приложения | <kbd>Ctrl</kbd> + <kbd>2</kbd> |
| снимок в буфер обмена | <kbd>Ctrl</kbd> + <kbd>P</kbd> |
| начать или остановить запись | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> |
| во весь экран | <kbd>F11</kbd> |

<details>
<summary>все сочетания и как их поменять</summary>

| действие | клавиши | имя в настройках |
| --- | --- | --- |
| домой | <kbd>Esc</kbd> или <kbd>Ctrl</kbd> + <kbd>H</kbd> | `home` |
| назад в приложении | <kbd>Alt</kbd> + <kbd>←</kbd> | `back` |
| открытые приложения | <kbd>Ctrl</kbd> + <kbd>2</kbd> | `switcher` |
| пункт управления | <kbd>Ctrl</kbd> + <kbd>4</kbd> | `control` |
| уведомления | <kbd>Ctrl</kbd> + <kbd>5</kbd> | `notices` |
| найти приложение | <kbd>F4</kbd> или <kbd>Ctrl</kbd> + <kbd>K</kbd> | `apps` |
| siri | <kbd>Ctrl</kbd> + <kbd>S</kbd> | `siri` |
| блокировка | <kbd>Ctrl</kbd> + <kbd>L</kbd> | `lock` |
| разбудить и смахнуть экран блокировки (код вводишь сам) | <kbd>Ctrl</kbd> + <kbd>U</kbd> | `unlock` |
| затемнить экран самого айфона | <kbd>Ctrl</kbd> + <kbd>D</kbd> | `dim` |
| громкость айфона: громче, тише | <kbd>Ctrl</kbd> + <kbd>]</kbd>, <kbd>Ctrl</kbd> + <kbd>[</kbd> | `volume-up`, `volume-down` |
| выключить звук айфона | <kbd>Ctrl</kbd> + <kbd>\\</kbd> | `mute` |
| включить или выключить звук на компьютере | <kbd>Ctrl</kbd> + <kbd>M</kbd> | `sound` |
| скопировать с айфона | <kbd>Ctrl</kbd> + <kbd>C</kbd> | `copy` |
| вставить с компьютера | <kbd>Ctrl</kbd> + <kbd>V</kbd> | `paste` |
| только положить в буфер айфона | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>V</kbd> | `push` |
| скопировать текст с экрана | <kbd>Alt</kbd> + <kbd>C</kbd> | `words` |
| снимок в буфер обмена | <kbd>Ctrl</kbd> + <kbd>P</kbd> | `shot` |
| начать или остановить запись | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> | `record` |
| экранная клавиатура | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>K</kbd> | `keyboard` |
| повернуть картинку | <kbd>Alt</kbd> + <kbd>H</kbd> | `turn` |
| во весь экран | <kbd>F11</kbd> или <kbd>Alt</kbd> + <kbd>Enter</kbd> | `full` |
| окно больше, меньше, обычный размер | <kbd>Ctrl</kbd> + <kbd>+</kbd>, <kbd>Ctrl</kbd> + <kbd>−</kbd>, <kbd>Ctrl</kbd> + <kbd>0</kbd> | `zoom-in`, `zoom-out`, `zoom` |
| выйти | <kbd>Ctrl</kbd> + <kbd>W</kbd> или <kbd>Ctrl</kbd> + <kbd>Q</kbd> | `quit` |

закрой программу, открой `%LOCALAPPDATA%\OpenMirroring\viewer.json` и впиши свои клавиши в `keys`, например:

```json
"keys": { "home": ["Ctrl+H"], "lock": ["Ctrl+Shift+L"] }
```

</details>

## помощь

| что случилось | что делать |
| --- | --- |
| нет картинки | разблокируй айфон. во время звонка, съёмки или записи звука ios не отдаёт экран, картинка вернётся сама |
| айфон не подключается | проверь, что оба устройства в одной сети, а режим разработчика включён |
| пара не работает | выбери в меню «сбросить пару…», удали старую запись в paired computers и создай пару заново |
| печатает не на том языке | айфон берёт язык из windows, добавь этот язык и на айфоне |
| не распознаётся текст | добавь нужный язык в языковых параметрах windows |

после обновления ios программа может на время сломаться.

## сборка

нужны windows x64, [rust](https://rustup.rs) и инструменты сборки c++ из visual studio вместе с windows sdk.

```powershell
git clone https://github.com/alekseykatz/OpenMirroring.git
cd OpenMirroring
cargo build --release
```

готовый файл: `target\release\OpenMirroring.exe`.

## связь

баги и идеи пиши в [issues](../../issues). укажи версии windows и ios и шаги, после которых всё ломается. перед отправкой журнала убери из него личное.

## лицензия

[gpl-3.0](LICENSE). если распространяешь изменённую версию, её код тоже должен быть открыт под этой лицензией. библиотеки в папке `ffmpeg` взяты из [ffmpeg](https://ffmpeg.org) 9.0.2, их лицензия lgpl 2.1 или новее.

apple, iphone и ios – товарные знаки apple inc. openmirroring не связан с apple и не одобрен ею.
