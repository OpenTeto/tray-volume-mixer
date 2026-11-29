# Tray Volume Mixer

Windows sistem tepsisinde (System Tray) çalışan, her uygulama için ayrı ayrı **Ses Azalt / Ses Artır / Sessize Al (Mute)** global kısayolları atayabildiğin ultra hafif Rust ses karıştırıcısı.

## Özellikler

- **Uygulama Bazlı WASAPI Ses Kontrolü:** Windows Core Audio API ile Spotify, Discord, Chrome, oyunlar vb. her uygulamanın sesini ayrı ayrı yönetir (aynı uygulamanın birden fazla oturumunu birlikte kontrol eder).
- **Uygulama Başına 3 Global Kısayol:** Her uygulama için **Ses Azalt**, **Ses Artır** ve **Mute (Sessize Al)** kısayolu (Numpad tuşları dahil) atanabilir.
- **Logaritmik (Algısal) Ses Eğrisi:** İnsan kulağına uygun `^2.2` algısal eğri ile düşük seslerde ince, yüksek seslerde dengeli geçiş sağlar.
- **Minimalist Köşe OSD:** Kısayolla ses değiştiğinde sağ alt köşede uygulamanın kendi simgesiyle küçük (`196×44 px`) bir ses barı çıkıp yumuşakça kaybolur; oyun veya tam ekran uygulamalarda odağı çalmaz.
- **Ultra Hafif Mimari (~2 MB RAM, %0 CPU):** Arka planda sadece saf Win32 tepsi daemon'u çalışır; minimalist koyu `egui` ayar penceresi yalnızca tepsi ikonuna tıklandığında açılır ve kapatıldığında belleği tamamen serbest bırakır.
- **Otomatik Kayıt:** Ayarlar `%APPDATA%\tray-volume-mixer\config.json` dosyasında saklanır; kapalı uygulamalar için de önceden kısayol eklenebilir.

## Derleme ve Kurulum

```powershell
# Release derleme (konsol penceresi olmadan)
cargo build --release

# Yerel kurulum + Windows Start Menü kısayolu
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

Kurulumdan sonra Başlat Menüsü'nden **Tray Volume Mixer** diye aratıp doğrudan açabilirsin.
Arka planda pencere açmadan başlatmak için `--tray-only` parametresi kullanılabilir.
