# Чужой код и шрифты

| Что | Лицензия | Исходники |
| --- | --- | --- |
| LibreHardwareMonitorLib 0.9.6 | MPL-2.0 | https://github.com/LibreHardwareMonitor/LibreHardwareMonitor |
| DiskInfoToolkit, RAMSPDToolkit-NDD, BlackSharp.Core | MPL-2.0 | https://www.nuget.org/packages/DiskInfoToolkit, https://www.nuget.org/packages/RAMSPDToolkit-NDD, https://www.nuget.org/packages/BlackSharp.Core |
| HidSharp 2.6.4 | Apache-2.0 | https://www.nuget.org/packages/HidSharp |
| System.* | MIT | https://github.com/dotnet |
| Шрифты Sofia Sans | OFL-1.1, текст в `assets/fonts/OFL.txt` | https://github.com/lettersoup/Sofia-Sans |

Шрифты изменены: включены русские начертания букв и цифры одной ширины (`tools/fix_fonts.py`).

Крейты Rust и их версии перечислены в `Cargo.lock`: MIT, Apache-2.0 и похожие, один крейт под MPL-2.0.

Драйвер PawnIO в комплект не входит, его ставит winget по нажатию кнопки.
