<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/icon-white.png">
    <img src="docs/icon.png" width="112" alt="Иконка OpenMirroring">
  </picture>
</p>

<h1 align="center">OpenMirroring</h1>

<p align="center">
  <strong>Пользуйтесь своим iPhone с компьютера. Без AirPlay.</strong><br>
  Аналог iPhone Mirroring от Apple для Windows с открытым исходным кодом<br>
  Wi-Fi · Звук · Управление мышью и клавиатурой · Общий буфер обмена · Файлы · Запись экрана
</p>

<p align="center">
  <a href="https://github.com/alekseykatz/OpenMirroring/releases/latest"><img src="docs/download.ru.svg" alt="Скачать OpenMirroring 1.1"></a>
</p>

<p align="center">
  <a href="https://github.com/alekseykatz/OpenMirroring/actions/workflows/ci.yml"><img src="https://github.com/alekseykatz/OpenMirroring/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/alekseykatz/OpenMirroring/releases/latest"><img src="https://img.shields.io/badge/version-1.1-0A7AFF" alt="Версия 1.1"></a>
  <img src="https://img.shields.io/badge/Windows-x64-0078D4" alt="Windows x64">
  <img src="https://img.shields.io/badge/iOS-27%2B-5E5CE6" alt="iOS 27 или новее">
  <img src="https://img.shields.io/badge/Rust-v1.100.1-B7410E" alt="Написано на Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-3DA639" alt="Лицензия GPL-3.0"></a>
</p>

<p align="center">
  <a href="#быстрый-старт">Быстрый старт</a> · <a href="#возможности">Возможности</a> · <a href="#сравнение">Сравнение</a> · <a href="#клавиши">Клавиши</a> · <a href="#если-что-то-не-работает">Помощь</a> · <a href="#сборка-из-исходников">Сборка</a>
</p>

<p align="center"><a href="README.md">English</a> · <strong>Русский</strong></p>

![Начальный экран и создание пары в тёмной и светлой теме](docs/screenshot.ru.png)

OpenMirroring показывает экран iPhone в окне Windows и позволяет управлять телефоном мышью и клавиатурой. AirPlay, Bluetooth и кабель не используются: программа подключается по Wi-Fi через режим разработчика iOS. Приложение на телефон ставить не нужно. Изображение и звук идут прямо с iPhone на компьютер, без облака.

## Скачать

**Windows 10 / 11 x64** · один файл, всё нужное уже внутри

| Версия | Файл | Размер | Изменения |
|---|:---:|:---:|:---:|
| **1.1** | **[Скачать EXE](https://github.com/alekseykatz/OpenMirroring/releases/latest/download/OpenMirroring.exe)** | 15 МБ | [Описание](https://github.com/alekseykatz/OpenMirroring/releases/latest) |

- **Установка не нужна.** Просто запустите файл.
- **Удаление.** Удалите exe и папку `%LOCALAPPDATA%\OpenMirroring`.
- **Контрольная сумма.** SHA-256 файла лежит рядом, в `SHA256SUMS.txt`.

> [!NOTE]
> Windows может предупредить о неизвестном издателе: у файла нет платной цифровой подписи. Обновления iOS могут временно нарушить работу программы.

## Быстрый старт

1. Подключите iPhone и компьютер к одной сети Wi-Fi.
2. На iPhone включите **Настройки → Конфиденциальность и безопасность → Режим разработчика**.
3. Запустите OpenMirroring и нажмите **«Создать пару»**.
4. На iPhone откройте **Настройки → Разработчик → Paired Computers** (или **Paired Macs**), выберите **OpenMirroring** и введите код из окна программы.

Пара создаётся один раз, дальше iPhone подключается сам. Если спросит брандмауэр Windows, разрешите доступ к сети. При первом подключении может понадобиться интернет, чтобы скачать образ разработчика Apple.

### Что нужно

| | |
|---|---|
| **Компьютер** | Windows 10 или 11, x64 |
| **Телефон** | iPhone с iOS 27 или новее и включённым режимом разработчика |
| **Сеть** | Общая сеть Wi-Fi, которой вы доверяете |

На iOS 26 и более ранних версиях программа не работает: передавать экран этим способом iPhone умеет только начиная с iOS 27.

## Возможности

- **Экран и звук.** Окно в форме iPhone, размер меняется за край, есть полный экран и режим поверх всех окон. Видео декодирует видеокарта, а если она не подходит, процессор.
- **Мышь.** Касания и свайпы левой кнопкой, прокрутка колесом, масштаб через <kbd>Ctrl</kbd> + колесо. Работают кнопки на рамке: громкость, блокировка, беззвучный режим. Правая кнопка открывает меню.
- **Клавиатура.** Печатайте на iPhone с компьютера. Язык ввода меняется вслед за Windows.
- **Поиск приложений.** Нажмите <kbd>F4</kbd>, введите название, и приложение откроется на iPhone.
- **Буфер обмена.** Текст и картинки сами копируются в обе стороны. То, что менеджер паролей пометил как личное, остаётся на компьютере.
- **Файлы.** Бросьте файлы в окно, чтобы вставить их на iPhone, до 200 МБ за раз. Вытяните фото или файл из окна, чтобы сохранить на компьютер.
- **Текст с экрана.** Обведите мышью любой текст, даже на картинке, и он скопируется.
- **Снимки и запись.** Снимок экрана попадает в буфер обмена. Запись можно ставить на паузу, она сохраняется в MP4.
- **Затемнение iPhone.** Экран самого телефона можно погасить, пока вы пользуетесь им с компьютера.
- **Оформление.** Русский и английский язык, светлая и тёмная тема вслед за Windows.

## Сравнение

| | OpenMirroring | Apple iPhone Mirroring | Microsoft Phone Link («Связь с телефоном») |
|---|:---:|:---:|:---:|
| **Компьютер** | Windows 10 / 11 | Mac с macOS 15+ | Windows 10 / 11 |
| **Видеть экран iPhone и управлять им** | ✓ | ✓ | – |
| **Пользоваться iPhone в руке в то же время** | ✓ | – | ✓ |
| **Уведомления iPhone на компьютере** | – | ✓ | ✓ |
| **Звонки на компьютере** | – | в других приложениях Mac | ✓ |
| **Работает в ЕС** | ✓ | – | ✓ |
| **Что нужно на iPhone** | iOS 27+, режим разработчика, один раз создать пару | iOS 18+, тот же аккаунт Apple, Bluetooth, телефон заблокирован и рядом | iOS 16+, Bluetooth |

## Клавиши

| Действие | Клавиши | Имя в настройках |
|---|---|---|
| Домой | <kbd>Esc</kbd> или <kbd>Ctrl</kbd> + <kbd>H</kbd> | `home` |
| Назад в приложении | <kbd>Alt</kbd> + <kbd>←</kbd> | `back` |
| Открытые приложения | <kbd>Ctrl</kbd> + <kbd>2</kbd> | `switcher` |
| Пункт управления | <kbd>Ctrl</kbd> + <kbd>4</kbd> | `control` |
| Уведомления | <kbd>Ctrl</kbd> + <kbd>5</kbd> | `notices` |
| Найти приложение | <kbd>F4</kbd> или <kbd>Ctrl</kbd> + <kbd>K</kbd> | `apps` |
| Siri | <kbd>Ctrl</kbd> + <kbd>S</kbd> | `siri` |
| Блокировка | <kbd>Ctrl</kbd> + <kbd>L</kbd> | `lock` |
| Разбудить и смахнуть экран блокировки (код вводите вы) | <kbd>Ctrl</kbd> + <kbd>U</kbd> | `unlock` |
| Затемнить экран самого iPhone | <kbd>Ctrl</kbd> + <kbd>D</kbd> | `dim` |
| Громкость iPhone: громче, тише | <kbd>Ctrl</kbd> + <kbd>]</kbd>, <kbd>Ctrl</kbd> + <kbd>[</kbd> | `volume-up`, `volume-down` |
| Беззвучный режим iPhone | <kbd>Ctrl</kbd> + <kbd>\\</kbd> | `mute` |
| Включить или выключить звук на компьютере | <kbd>Ctrl</kbd> + <kbd>M</kbd> | `sound` |
| Скопировать с iPhone | <kbd>Ctrl</kbd> + <kbd>C</kbd> | `copy` |
| Вставить с компьютера | <kbd>Ctrl</kbd> + <kbd>V</kbd> | `paste` |
| Только положить в буфер iPhone | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>V</kbd> | `push` |
| Скопировать текст с экрана | <kbd>Alt</kbd> + <kbd>C</kbd> | `words` |
| Снимок в буфер обмена | <kbd>Ctrl</kbd> + <kbd>P</kbd> | `shot` |
| Начать или остановить запись | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> | `record` |
| Экранная клавиатура | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>K</kbd> | `keyboard` |
| Повернуть картинку | <kbd>Alt</kbd> + <kbd>H</kbd> | `turn` |
| Во весь экран | <kbd>F11</kbd> или <kbd>Alt</kbd> + <kbd>Enter</kbd> | `full` |
| Окно больше, меньше, обычный размер | <kbd>Ctrl</kbd> + <kbd>+</kbd>, <kbd>Ctrl</kbd> + <kbd>−</kbd>, <kbd>Ctrl</kbd> + <kbd>0</kbd> | `zoom-in`, `zoom-out`, `zoom` |
| Выйти | <kbd>Ctrl</kbd> + <kbd>W</kbd> или <kbd>Ctrl</kbd> + <kbd>Q</kbd> | `quit` |

Любое сочетание можно заменить. Закройте программу, откройте `%LOCALAPPDATA%\OpenMirroring\viewer.json` и впишите свои клавиши в `keys`, например:

```json
"keys": { "home": ["Ctrl+H"], "lock": ["Ctrl+Shift+L"] }
```

## Если что-то не работает

| Что случилось | Что делать |
|---|---|
| Нет изображения | Разблокируйте iPhone. Во время звонка, съёмки или записи звука iOS не отдаёт экран, картинка вернётся сама |
| iPhone не подключается | Проверьте, что оба устройства в одной сети, а режим разработчика включён |
| Пара не работает | Выберите в меню «Сбросить пару…», удалите старую запись в Paired Computers и создайте пару заново |
| Печатает не на том языке | iPhone берёт язык из Windows. Добавьте этот язык и на iPhone |
| Не распознаётся текст | Добавьте нужный язык в языковых параметрах Windows |

## Данные и приватность

Настройки, журнал и ключи пары лежат только на вашем компьютере, в `%LOCALAPPDATA%\OpenMirroring`. Записи экрана сохраняются в «Изображения» → OpenMirroring. Программа ничего не собирает, своего сервера у неё нет. Интернет нужен ей только для подготовки iPhone, когда это требуется: она скачивает образ разработчика Apple [с GitHub](https://github.com/doronz88/DeveloperDiskImage) и получает подпись для него у Apple.

> [!WARNING]
> Никому не отправляйте папку `phone`: в ней ключ доступа к вашему iPhone.

## Сборка из исходников

Нужны Windows x64, [Rust](https://rustup.rs) и инструменты сборки C++ из Visual Studio вместе с Windows SDK.

```powershell
git clone https://github.com/alekseykatz/OpenMirroring.git
cd OpenMirroring
cargo build --release
```

Готовый файл: `target\release\OpenMirroring.exe`.

## Как это устроено

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/scheme-dark.ru.svg">
    <img src="docs/scheme.ru.svg" width="680" alt="iPhone в режиме разработчика и OpenMirroring на Windows, связь по Wi-Fi">
  </picture>
</p>

<p align="center">Без AirPlay · Без кабеля · Без приложения на телефоне · Без облака</p>

| Файлы в `src` | За что отвечают |
|---|---|
| `net` | Поиск iPhone, пара, подключение, буфер обмена, файлы, приложения |
| `media` | Видео, звук и запись |
| `ui` | Окно, экраны, меню и анимации, рисуются через Direct2D |
| `input.rs`, `shortcuts.rs` | Мышь, клавиатура и сочетания клавиш |
| `lang.rs` | Переводы |

## Участие

Об ошибках и идеях пишите в [Issues](https://github.com/alekseykatz/OpenMirroring/issues). Укажите версии Windows и iOS и шаги, после которых возникла проблема. Перед отправкой журнала уберите из него личные данные.

## Лицензия

Код распространяется по лицензии [GPL-3.0](LICENSE). Если вы распространяете изменённую версию, её код тоже должен быть открыт под этой лицензией. Библиотеки в папке `ffmpeg` взяты из [FFmpeg](https://ffmpeg.org) 9.0.2, их лицензия LGPL 2.1 или новее.

Apple, iPhone и iOS являются товарными знаками Apple Inc. Проект не связан с Apple и не одобрен ею.
