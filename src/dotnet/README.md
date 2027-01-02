# Space3d games in C#

Games in C# on the [Space3d](../../README.md) engine. The engine (loop, physics, drawing, sound) is Rust, built once in
release mode. A game is one small dll of about 10 KB, so a changed line needs a C# compile and a restart inside the
page, and no Rust build.

**This is a preview.** It works in the browser, [on the desktop](#on-the-desktop) (Windows, Linux, macOS) and as a
native library for tests. Its C# names can change with every release, and C# sees only a part of the engine. What was
measured, what failed and what is missing: [docs/PROOF.md](docs/PROOF.md).

**Which one to choose.** C#: small games, up to about a thousand things with rules of their own, alone or
[together](#multiplayer) within the limits below. Rust: large online games, very many things, or the best speed there
is. Going from C# to Rust later means writing the rules again; scene files, pictures and sounds stay.

```csharp
public sealed class Ball : Behaviour<RollAndCollect>
{
    public float Speed = 6f, Jump = 5.5f; // the scene file can set these

    public override void Tick()
    {
        var stick = Input.Stick("move");
        var want = new Vector3(stick.X, 0, -stick.Y) * Speed;
        Velocity = Maths.Lerp(Velocity with { Y = 0 }, want, 8f * Time.Step) with { Y = Velocity.Y };
        if (Input.Pressed("jump") && Physics.Ray(Position, Dir.Down, 0.6f, ignore: Entity).Hit)
            Velocity = Velocity with { Y = Jump };
    }

    public override void Hit(Entity other)
    {
        if (other.Get<Cube>() is { } cube) Game.Collect(cube);
    }
}
```

There are two ways to begin: from the repository, with Rust, as below; or with the finished [bundle](#the-bundle)
of a release and nothing but the .NET SDK.

## From nothing to a game in the browser

You need

- [Rust](https://rustup.rs); rustup takes the right version by itself,
- the [.NET SDK 11](https://dotnet.microsoft.com/download), without any workload,
- [Node](https://nodejs.org) 24 or newer,
- on Linux what the engine needs: `libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libdbus-1-dev pkg-config`,
- and, if you like, `wasm-opt` from [binaryen](https://github.com/WebAssembly/binaryen/releases), which makes the engine a
  little smaller.

On Windows run the commands in Git Bash. When the `dotnet` on your path is an older one, name the right one:
`export SPACE3D_DOTNET=/path/to/dotnet`.

```bash
git clone https://github.com/SpaceCorps/Space3d
cd Space3d/src/dotnet
cargo install wasm-bindgen-cli --locked --version 0.2.130

bash tools/build-engine.sh web      # the engine for the browser: many minutes, once
bash tools/build-dotnet.sh          # .NET, the C# library and the compile service: a minute, once
node tools/build-site.mjs           # puts both together
node tools/serve.mjs samples/roll-and-collect
```

Play at <http://localhost:4780/?live>: arrow keys or WASD roll the ball, Space jumps. Then change a line in
`samples/roll-and-collect/src/Game.cs`, for example `Jump = 5.5f` to `Jump = 9f`, and save. The page plays the new game;
a mistake shows as a message with file and line, and the old game goes on.

`node tools/serve.mjs templates/basic` plays the other game, which also takes a finger.

## On the desktop

Desktop builds target x64 and ARM64 on Windows (`win-x64`, `win-arm64`), Linux
(`linux-x64`, `linux-arm64`) and macOS (`osx-x64`, `osx-arm64`). Choose the same runtime identifier
for the SDK, player and server. Check [downloads](https://space3d.dev/downloads/#dotnet) for the
files available for a particular release. A starter kit includes all three .NET components, the
matching references and Gem Hunt. Extract it and run `dotnet build -c Release` followed by
`dotnet run --project tests -c Release` in the folder containing `Game.csproj`.

The desktop player and tests load the engine from `runtime/` beside the program. Keep the whole directory together,
including any Rust standard library it ships with. On Windows the native `runtime/space3d.dll` and the managed
`Space3d.dll` would overwrite each other in one folder. For a game build, use the .NET bundles for the same
release. You only need the separate Rust SDK archive when developing in Rust.

When building the bundles from source, `bash tools/bundle.sh native` needs Python 3.11 or newer. It builds the Rust
SDK once and packages its engine in both archives. To reuse an already verified SDK, set `SPACE3D_RUNTIME_SDK`
to its absolute directory containing `manifest.json` and `bin/`. The `SPACE3D_NATIVE` override still takes a path to
the native library itself. After packing all three archives, run
`python tools/desktop_runtime.py --verify win-x64` (substitute the target identifier above) to compare their engine bytes.

The same game, with the same dll, runs as a program of its own: a window, sound, keyboard and mouse. The **player**
(`src/Space3d.Player`) is that program, published with .NET inside, with the engine library beside it and the game in
`game/`. A release has one for each desktop target, `space3d-dotnet-player-<system>.zip`.
Unpack it into the game's `space3d` folder as in [the bundle](#the-bundle), and `dotnet build` also makes the program,
by copying only:

```bash
dotnet build                               # bin/desktop/<system>/<the game's title>, beside bin/page
dotnet build -p:Space3dSystem=linux-x64    # for another system, with its player unpacked too
```

**To ship it**, build with `dotnet build -c Release` and zip the folder `bin/desktop/<system>/`. Nobody needs .NET, an
SDK or a compiler to play it. (A build without `-c Release`, `bin/page` too, holds the full paths of your sources, for
breakpoints.) A program for Linux or macOS that was built on Windows needs `chmod +x` once there, and macOS asks before
it opens a program from the internet that is not signed (`xattr -dr com.apple.quarantine <folder>`). On Linux it needs a
graphics driver and `libasound2 libudev1 libdbus-1-3 libxkbcommon-x11-0`, which desktops have (`libasound2t64` on Ubuntu
24.04).

**While you write it**, start the program with `--watch`: each `dotnet build` then starts the new game in the same
window. Mouse buttons are keys (`Input.Button("fire", Key.MouseLeft)`), and `Input.Mouse` and `Input.ScreenSize` say
where the mouse is. An error of the game shows over the picture, with file and line; opened by a double click on
Windows, the lines of the program go to a `.log` file beside it.

```text
<player> [game folder] [--watch] [--keys steps.txt] [--seed n] [--server url] [--name name]
```

For a check without a person, the engine's switches work: `SPACE3D_HEADLESS=640x360` opens no window,
`SPACE3D_SCREENSHOT=shot.png` with `SPACE3D_SCREENSHOT_AT_FRAME=300` writes a picture and ends, and
`--keys` presses keys at ticks, from lines like `60 ArrowRight down` or `90 mouse 640 200`.

From the repository, with Rust: `bash tools/build-engine.sh native && bash tools/build-dotnet.sh`, then
`node tools/player.mjs win-x64 samples/roll-and-collect` (use your desktop identifier) makes
`artifacts/desktop/roll-and-collect-win-x64/`.

## On a phone

The Android and iOS apps of a game add this. A desktop or web game that calls none of it is as before.

- **Touch.** A finger is the mouse too (`Input.Mouse`, `Key.MouseLeft`), and it drags the stick of `Input.Drag`.
- **Buttons on the screen** work on every platform, for a finger or the mouse. `Input.ScreenButton("jump", "Jump")` puts
  one in the bottom right corner (`corner:` names another, and `Corner.Centre` is a row just below the middle), and
  `Input.Pressed`, `Held` and `Released` of `"jump"` read it, together with the keys that `Input.Button` gave it. A finger
  that comes down on a button is no mouse and no stick until it goes up. `Input.RemoveScreenButton("jump")` takes it away.
- **Cutout and size.** Texts and buttons stay clear of the camera's cutout and the home bar. On a phone, text is about as
  large as the phone's own, or a little smaller on a narrow one, so that the short side of the screen is never less than
  420 points. A tablet keeps the size that its system asks for.
- **Leaving the app.** `Game.Paused()` runs when the app leaves the screen and `Game.Resumed()` when it is back; no tick
  runs in between. Gem Hunt pauses there and waits for its player. A message sent in `Paused`, or an `App.Quit()` there,
  waits until the app is back.
- **Closing.** `App.Quit()` closes a desktop game's window or an Android app. An iPhone app and a web page stay.

A test calls `Pause()` and `Resume()` of its `TestGame`, puts fingers on `ButtonCentre("jump")` or elsewhere, sets
`TouchAsMouse` to have them be the mouse too, as on a phone, and reads `QuitAsked`.

## On Android

A game made from the template also becomes an app for Android 9 and newer, on phones and tablets (arm64) and on the
emulators of a PC (x86_64). It is the same C#; the engine's library runs the game inside Android's `NativeActivity`.
Releases after 0.2.0 bring what it takes as `space3d-dotnet-android.zip`: that library for both processors,
`Space3d.dll` and `Space3d.Hosting.dll`, `android.props` (how a game becomes an app), `MainActivity.cs` and the
template. **This is a first version:** only emulators have run it, without sound, and no phone yet.

On the computer that builds (Windows, macOS or Linux) you need the .NET SDK 11, its Android workload, a JDK 21 and an
Android SDK with platform 37; no Rust and no NDK. [How to get the JDK and the
SDK](https://learn.microsoft.com/en-us/dotnet/android/getting-started/installation/dependencies). On Windows run the
commands in Git Bash. A new game:

```bash
dotnet workload install android --version 11.0.101.2    # once

mkdir -p my-game/space3d && cd my-game
unzip -qo ../space3d-dotnet-android.zip -d space3d      # beside the other parts of the same release, if you have them
cp -r space3d/template/. .                              # Gem Hunt, to start from
dotnet publish android -c Release                       # the APK, signed with this computer's debug key
```

A game that you have already, made from the template, needs only the app's folder: unpack the zip into its `space3d`
in the same way, and `cp -r space3d/template/android .`, which changes none of its files. The app is called Gem Hunt,
with the ID `com.example.gemhunt`, until you change that in `android/Game.Android.csproj`.

To put the APK on a phone, switch on USB debugging there (tap the build number seven times under About phone, then turn
it on under Developer options), connect it and run `adb`, which is in the SDK's `platform-tools`:

```bash
<the SDK>/platform-tools/adb install -r android/bin/Release/net11.0-android/publish/com.example.gemhunt-Signed.apk
```

Or copy the APK to the phone and open it there.

Where the build does not find the SDK or the JDK, name them with `-p:AndroidSdkDirectory=<the SDK>` and
`-p:JavaSdkDirectory=<the JDK>`. The APK is about 40 MB; `-r android-arm64` makes one for phones only, about half of
that, in `android/bin/Release/net11.0-android/android-arm64/publish/`.

Google Play wants an app bundle signed with your own key, and an update installs only when it is signed with the same
key as the app it replaces. Make the key once, with the JDK's `keytool`. Keep it, and its password, safe and out of the
game's folder: without them there can be no update of the app. The build looks for files from `android/`, so give full
paths:

```bash
<the JDK>/bin/keytool -genkeypair -keystore <your folder>/upload.keystore -alias upload \
  -keyalg RSA -keysize 2048 -validity 10000       # asks for a password and your name
# Save that password in two files, store.txt and key.txt: one file cannot serve both where an APK is signed.
dotnet publish android -c Release -p:AndroidPackageFormats=aab -p:AndroidKeyStore=true \
  -p:AndroidSigningKeyStore=<your folder>/upload.keystore -p:AndroidSigningKeyAlias=upload \
  -p:AndroidSigningKeyPass=file:<your folder>/key.txt -p:AndroidSigningStorePass=file:<your folder>/store.txt
```

`android/Game.Android.csproj` has the app's ID (change `com.example.gemhunt` before you hand it out), title and version,
`android/AndroidManifest.xml` its permissions and `android/Resources` its icon; it plays in landscape, either way round.

[Multiplayer](#multiplayer) works in the app as on a desktop, and a released game reaches its server over `https://`.
While you develop, `adb reverse tcp:7777 tcp:7777` lets a phone on a cable, or an emulator, reach a server on your
computer at the default address. CI plays [the arena](samples/arena) as an app against a desktop player: a finger walks
it, a button on the screen greets, it comes back after Android froze it in the background and the server removed it, and
it deletes its account, which both app stores want a game with accounts to offer
([deleting the account](#deleting-the-account)). A server on the
player's own network behind `https` (at a 192.168.x.x or 10.x address) would also need `ACCESS_LOCAL_NETWORK` of
Android 17, asked for while the app runs, which the app does not do.

Back puts the game in the background when it was started from its icon, and ends it otherwise; on Android 9 to 12 it is
`Escape` to the game, which may close with `App.Quit()` (the template pauses). What the game throws is shown over the
picture, and
`adb logcat -s space3d RustStdoutStderr` shows it, with the game's `Log.Info` and `Log.Warn` lines and the engine's
warnings. A Release build can leave the game's own file and line out of that trace, for the JIT inlines code that runs
often into the engine; a Debug build (`-c Debug`, its APK under `bin/Debug`) names them, and so does
`-p:TieredPGO=false`, at a cost in speed.

From the repository, with Rust: `ANDROID_NDK_HOME=<an NDK r28 or newer> bash tools/bundle.sh android` makes the zip in
`artifacts/bundle`. `bash tools/check-apk.sh <apk>` checks an APK's signature, the processors of its libraries and its
alignment for 16 KB pages and its icon, and prints its sizes. `ANDROID_HOME=<the SDK> node tools/try-android.mjs <apk>`
plays the template's app on a running x86_64 emulator: a finger drags, taps the pause button and leaves the app, and the
text must stay clear of an emulated camera cutout. Start that one with `-gpu lavapipe`, for with SwiftShader (emulator
37.2) only one of the first frames reaches the screen. CI does all of this from the zip alone (`dotnet-android.yml`).

## On iOS

A game made from the template also becomes an app for iPhones and iPads (iOS 15 and newer), and for the Simulator of a
Mac with Apple silicon. It is the same C#: the engine's library is linked into the app, and `Program.cs` runs the game as
the desktop player does. Releases after 0.2.0 bring what it takes as `space3d-dotnet-ios.zip`: the engine as an
XCFramework, `Space3d.dll` and `Space3d.Hosting.dll`, `ios.props` (how a game becomes an app), `Program.cs` and the
template.

On the Mac you need the .NET SDK 11, its iOS workload, and Xcode 27.3 with an iOS Simulator; no Rust.

```bash
sudo dotnet workload install ios --version 11.0.101.2   # once; without sudo where .NET is in your home folder

mkdir -p my-game/space3d && cd my-game
unzip -qo ../space3d-dotnet-ios.zip -d space3d          # beside the other parts of the same release, if you have them
cp -r space3d/template/. .                              # Gem Hunt, to start from
dotnet build ios -c Release -p:RuntimeIdentifier=iossimulator-arm64
```

A game that you have already, made from the template, needs only the app's folder: unpack the zip into its `space3d`
in the same way, and `cp -r space3d/template/ios .`, which changes none of its files. The app is called Gem Hunt, with
the ID `com.example.gemhunt`, until you change that in `ios/Game.iOS.csproj`. `ios/Info.plist` says how iOS starts it
(in landscape, either way round) and `ios/PrivacyInfo.xcprivacy` what it says about privacy.

To run it on a simulator, with Apple's tools:

```bash
open -a Simulator                       # and start an iPhone in it, if none runs
xcrun simctl install booted ios/bin/Release/net11.0-ios27.3/iossimulator-arm64/Game.iOS.app
SIMCTL_CHILD_CFLOG_FORCE_STDERR=1 xcrun simctl launch --console-pty booted com.example.gemhunt
```

The last command shows what the app writes, until you stop it. What the game throws is shown over the picture too.

An iPhone or iPad takes an app only when it is signed with the certificate and provisioning profile of an Apple account,
which the bundle cannot bring. Without them, `dotnet build ios -c Release -p:RuntimeIdentifier=ios-arm64
-p:EnableCodeSigning=false` shows that the app builds for them, and no more. With your own Apple account, you still have
to do this, none of which has been tried here:

1. Join the [Apple Developer Program](https://developer.apple.com/programs/) (paid, by the year).
2. Change `com.example.gemhunt` to an ID of your own, and register it in your account.
3. Make a certificate and a provisioning profile for that ID: a development one (with the phone's ID in it) for your own
   iPhone, an Apple Distribution one for TestFlight and the App Store.
4. To try the game on your own iPhone, connect it, switch on Developer Mode there (Settings, Privacy & Security; iOS 16
   and newer), build with the development certificate and profile, and install the app with Xcode's `devicectl` (or in
   its Devices and Simulators window):

   ```bash
   dotnet build ios -c Release -p:RuntimeIdentifier=ios-arm64 \
     -p:CodesignKey="Apple Development: <your name> (<id>)" -p:CodesignProvision="<the development profile's name>"
   xcrun devicectl list devices      # the iPhone's identifier
   xcrun devicectl device install app --device <identifier> ios/bin/Release/net11.0-ios27.3/ios-arm64/Game.iOS.app
   ```

5. Give the app your icon: the template's is a placeholder, the three PNGs of `ios/Icons`. The App Store also wants one
   of 1024×1024, which takes an asset catalog: put `ios/Assets.xcassets/AppIcon.appiconset` there and
   `<AppIcon>AppIcon</AppIcon>` in `ios/Game.iOS.csproj`, and take the two `CFBundleIcons` entries out of
   `ios/Info.plist`.
6. Make the `.ipa` (it lands in `ios/bin/Release/net11.0-ios27.3/ios-arm64/publish/`), upload it to App Store Connect
   with Apple's Transporter, and hand it out with TestFlight or send it to review:

   ```bash
   dotnet publish ios -c Release -p:RuntimeIdentifier=ios-arm64 -p:ArchiveOnBuild=true \
     -p:CodesignKey="Apple Distribution: <your name> (<team>)" -p:CodesignProvision="<the profile's name>"
   ```

7. Answer App Store Connect's questions on privacy and encryption (the engine brings its own TLS, for multiplayer).
   `ios/PrivacyInfo.xcprivacy` gives the reasons that .NET needs; the engine's own use of Apple's APIs has not been
   checked against it. Add what your game and its packages use.

No iPhone or iPad has run a game yet, and touch is untested there.

From the repository, with Rust, on a Mac: `bash tools/bundle.sh ios` makes the zip in `artifacts/bundle`, and
`bash tools/check-app.sh <app>` checks what a built app has in it. CI does both, and from the zip alone builds the
template's app and plays it on a simulator (`dotnet-ios.yml`). `src/Space3d.iOS`, the first proof, builds Gem Hunt
from the repository's own projects (CI no longer builds it):

```bash
dotnet workload install ios --version 11.0.101.2
bash tools/build-engine.sh ios              # the engine for iPhones and the simulator, once
dotnet build src/Space3d.iOS -c Release -p:RuntimeIdentifier=iossimulator-arm64
node tools/try-ios.mjs artifacts/dotnet/bin/Space3d.iOS/release_iossimulator-arm64/Space3d.iOS.app
```

`try-ios.mjs` runs it on a new simulator, waits for C#'s ticks in the log and checks a picture of the screen. A build
for iPhones (`-p:RuntimeIdentifier=ios-arm64`) needs a signature to run on one; `-p:EnableCodeSigning=false` builds it
without. No iPhone has run it, and touch is untested there: `simctl` cannot tap a simulator. Its icon (`Icons/`) is
plain files that `Info.plist` names; the App Store would want an asset catalog. Multiplayer is untried on iOS: the
simulator shares the Mac's network, so it reaches a server at `127.0.0.1`, while an iPhone needs an `https://` one.

## Multiplayer

A multiplayer game is written once, in one set of C# files: what server and players share, the rules of a room as a
class, and what each player sees. The server is a prebuilt program (`Space3d.Server`) that loads the game's dll.
Players play it on the web page and with the desktop player, in the same rooms.

```csharp
[NetInput] public struct Walk { public float X, Z; }                        // what a player holds down
[Replicated] public struct Runner { public float Speed; }                   // on things, everyone sees it
[NetMessage(SentBy.Client)] public struct Say { [MaxLength(80)] public string Text; }
[NetMessage(SentBy.Server)] public struct Said { [MaxLength(150)] public string Text; } // a name and a text

public sealed class Arena : NetRoom                                         // one object for each room
{
    public Arena() => On<Say>((player, say) => SendAll(new Said { Text = $"{player.Name}: {say.Text}" }));

    public override void Joined(NetPlayer player) =>
        Set(Spawn("assets/runner.ron", Vector3.Zero, player), new Runner { Speed = 5 });
}

public static class Rules
{
    [Movement] // run by the server, and at once by the player's own client
    public static void Walking(in Walk input, ref Pose pose, ref Runner runner, float dt)
    {
        var way = new Vector3(input.X, 0, input.Z);             // whatever that player's program says
        if (way.LengthSquared() > 1) way = Vector3.Normalize(way);
        pose.Position += way * runner.Speed * dt;
    }
}
```

A room has `Joined`, `Left`, `Start` and `Tick`; `Mode`; `Spawn`, `Despawn`, `SetPose`; `Set`, `Get` and `Remove` for
`[Replicated]` structs; `TryGetInput`; `Send`, `SendAll`, `On` and `Kick`; `Load` and `Save` for a player's
[saved data](#what-is-saved); `SubmitScore`, `EndMatch`, `Open` and `Close` for
[results and leaderboards](#results-and-leaderboards); `Players`, `Range` and `Below` (random).
`Input`, `Time`, `Ui`, `Physics` and the other parts of a single-player game do not exist on a server.

### What a player sees

A game joins with `Net.Connect()` and gets the things of its room as entities:

```csharp
public override void Start()
{
    Net.Input(() => new Walk { X = Input.Stick("walk").X, Z = -Input.Stick("walk").Y });   // every tick
    Net.OnCame(thing => thing.Paint(Net.IsMine(thing) ? new Colour(1, 0.4f, 0) : new Colour(0.1f, 0.4f, 1)));
    Net.On<Said>(said => Log.Info(said.Text));                                              // from the server
    Net.Connect();
}

public override void Tick()
{
    if (Input.Pressed("greet")) Net.Send(new Say { Text = "hello" });
}
```

- **Things.** What a room spawns comes as an entity made from its scene file, stands where the server has it, and goes
  when the server removes it (`Net.OnCame`, `Net.OnWent`, `Net.Things`, `Net.Mine`). The player's own thing moves at
  once by the `[Movement]` function, the others are interpolated. `Net.Get<Runner>(thing)` reads a `[Replicated]`
  struct. A dynamic body of a scene file becomes kinematic: the server decides where things are.
- **Connection.** `Net.Status`, `Net.OnStatus` and `Net.Why` say how it is. After a short drop the player joins again
  by itself and keeps its things (the server waits 20 seconds). With an account, a player who is gone longer, or whose
  server started again, asks for a room again for a minute (rooms are not saved, so it may be a new one); a
  [match](#modes-and-matches) or the room of a [lobby](#lobbies) that is lost is over instead. A game may
  also write `if (Net.Status == NetStatus.Offline) Net.Connect();` in `Tick`: tries start at least two seconds apart,
  and `Net.Why` says meanwhile why the last one failed. Written so, it comes back after a kick as well, and after a
  match that is over or found nobody, or a lobby that closed. (Not `!Net.Online`: that is true while a match is
  searched for and in a lobby, too, and `Net.Connect` stops the search or leaves the lobby.)
- **Address.** `--server` (on the page: `?server=` in its address), else the one given to `Net.Connect`, else
  `"server"` in `game.json`, else, on a web page, the address of the page itself (of a page of this computer only when
  the game server serves it, or on port 7777, so that `tools/serve.mjs` and its like still go to the server there), else
  `http://127.0.0.1:7777`.
  `<Space3dServer>https://host</Space3dServer>` in the game's project file writes `"server"` into `game.json`, for the
  program and for a page on another host. With `https://host` (or `https://host:port`) the player gets a guest account and
  joins a room by quick play, a match or a lobby; `http://` is only for this computer (`localhost`, `127.0.0.1`,
  `[::1]`). `ws://host:port/play` and `wss://` are the developer's way: only a name and no account, which the server
  allows only when it listens on this computer alone.
- **Accounts.** One guest account for each device and server, made at the first join. All that is kept on the device is
  a random secret: on the desktop in `online.db` in the folder `Space3d` of the local application data
  (`SPACE3D_DATA_DIR` names another), on the page in the browser's `localStorage`, which every page of the same origin
  can read, so give a game an origin of its own. There is no password and no recovery: lose the file, lose the account.
- **Deleting it.** Both app stores require that a player can delete their account in the game, a guest account too:
  `Net.DeleteAccount`, below.
- **Name.** `--name` (`?name=`), else the one given to `Net.Connect`, else the account's own (`Guest-` and six
  characters for a new one). `Net.Name` reads it and sets it: the account is renamed at once when signed in, else at the
  next sign-in, and the name set stays over the one given to `Net.Connect` until that gives another one. A room keeps
  the name a player came with. A name has at most 32 characters and is not unique: the account says who a player is
  (`Me.Id`), not the name.
- **Two players on one computer.** `--name` also picks the account: two names are two players, and two copies with one
  name push each other out. Without one, each copy of the desktop program that runs at the same time takes an account of
  its own; two tabs of the page are one account, and push each other out.
- **On the web page.** An `https` page can only reach an `https` or `wss` server, and a server on another origin has to
  list the page's in its CORS origins (the server as shipped lists those of `tools/serve.mjs`); a server that
  [serves the page](#put-it-online) needs neither. A browser stops a page
  that is not seen (a tab behind another, a minimised window), and after 10 seconds without a sign of a player the
  server drops it: when the page is seen again, the player joins again, with its things if the server still keeps them
  (20 seconds), else anew, or not at all when it was a match or a lobby's room. A search for a match on such a page stops
  matching within half a minute, until the page is seen again. A player in a lobby leaves it after 5 minutes unseen; one
  whose lobby starts meanwhile goes into its room when the page is seen again, if the room is still there.

### Modes and matches

The room class says what a game can be played as:

```csharp
[NetMode("play", Players = 8)]                 // rooms of up to 8 players, each on their own
[NetMode("duel", Teams = 2, TeamSize = 1)]     // matches of one against one
public sealed class Arena : NetRoom
{
    public override void Joined(NetPlayer player) => Log.Info($"{player.Name}: team {TeamOf(player)} of a {Mode}");
}
```

```csharp
// The player's program. With an account only: a ws:// address has one room, and no matches.
Net.Connect(mode: "play");     // into a room of the mode with a free seat, or a new one
Net.Match("duel");             // or: look for one other player, then into a room of the two
```

- **Modes.** A `[NetMode]` names a mode (1 to 32 of `A-Z a-z 0-9 _ . -`), and `room.Mode` is the one of a room.
  `Players = n` rooms take up to n players on no team; `Teams = t, TeamSize = s` are t teams of s. A game without any
  has the one mode "play" with 16 players. The developer's `ws://` room is one of "play", or else of the first mode,
  and takes as many players as that mode's rooms.
- **Quick play** (`Net.Connect`) puts a player into a room of the mode that has a free seat, else a new one. It never
  puts anyone into a room that a match was made for, and makes no teams. A changed program can ask it for a mode with
  `Teams` too, so look at `TeamOf(player) >= 0` before you count on a team.
- **Matches** (`Net.Match`) wait until enough players look for the same mode, of ratings near each other (the longer
  they wait, the further apart they may be). With `Teams` a match starts when every team is full; with `Players = n`
  when the room is full, or after a minute with two or more. Meanwhile `Net.Status` is `Searching` and `Net.Waited`
  says how many seconds it has been; `Net.Leave()` stops. A search that finds nobody within a minute ends as `Offline`
  with `Net.Why` "no match found". The match's room is its own: a player who loses it for good is not put into another
  one, and calls `Net.Match` again if the game wants that. A drop of up to 20 seconds is still bridged. A match can
  start a player short, as one may leave the search just as it is found: a room that needs all of them waits a while
  and then closes (`Close`), as the arena's does. An account may start 5 searches at once and 6 a minute; more wait.
- **On the server** each mode is a queue of the player service with the mode's name. To make them wait longer, or to
  start a `Players` mode only with more, give the queues in a config file (`--config`, `SPACE3D_CONFIG`;
  [../docs/server.md](../docs/server.md)). Yours replace all of those of the modes, so write one for every mode, with
  these keys; a `Players = n` mode is one team of n. A `Teams` mode needs `min_players = teams * team_size`: with less
  (2 when left out) a match starts after `max_wait` with teams that are not full.

  ```toml
  [[matchmaking.queues]]
  name = "play"          # [NetMode("play", Players = 8)]
  mode = "play"
  teams = 1
  team_size = 8
  min_players = 4        # a match starts with fewer than 8 once one has waited max_wait; else 2
  max_wait = "3m"        # how long a search lasts; else a minute

  [[matchmaking.queues]]
  name = "duel"          # [NetMode("duel", Teams = 2, TeamSize = 1)]
  mode = "duel"
  teams = 2
  team_size = 1
  min_players = 2        # teams * team_size, so that both teams are full
  ```

### Lobbies

Friends gather by a code: one makes a lobby, the others type its code, and its host starts it.

```csharp
// The player's program. With an account only.
Net.Host("play", 4);             // a lobby of the mode "play" for up to 4, with this player as its host
Net.Join("K7QXWM");              // or: into the lobby of that code

// In Tick.
if (Net.Lobby is { } lobby)      // Net.Status is Lobby
{
    Ui.Text("lobby", $"code {lobby.Code}: {string.Join(", ", lobby.Players.Select(one => one.Player.Name))}");
    if (Input.Pressed("ready")) Net.Ready();
    if (Input.Pressed("start")) Net.StartLobby();     // does nothing for a guest
}
```

- **Who can.** A lobby is of a mode without `Teams`, as a match with teams starts with its teams full, which `Net.Match`
  sees to: asked for another mode, `Net.Host` warns, and says why in `Net.Why` if the game is offline. It takes
  `maxPlayers` (8 unless said) or the mode's `Players`, whichever is fewer. A `ws://` address has no lobbies. A code is
  six of `A-Z 2-9` without `I` and `O`, and small letters count too.
- **Waiting.** `Net.Status` is `Lobby`, and `Net.Lobby` says its `Code`, whether this player is `Hosting`, `MaxPlayers`
  and the `Players` (`Player`, `Ready`, `Host`), anew whenever someone comes, goes or gets ready; `Net.Me` is set.
  `Net.Ready()` and `Net.Ready(false)` tell the others. The host is not held back by it and starts whenever they like,
  so a game that waits for everybody looks at each `Ready` before it calls `Net.StartLobby()`.
- **Start.** Everybody goes into one room of the mode, which is the lobby's alone: neither quick play nor a match's
  queue sends anybody else there. Its players are on no team, and `RatingOf` is their account's; the room knows that it
  is a lobby's (`FromLobby`), and `EndMatch` there records the result but changes no rating, since anyone can fill a
  lobby with accounts of their own. When no server has room, everybody stays in the lobby, `Net.Why` says so, and the
  host may start it again. As with a match, a room that is lost for good is not followed by another one.
- **Leaving.** `Net.Leave()` leaves a lobby, and so do `Net.Connect`, `Net.Match` and another `Net.Host` or `Net.Join`;
  `Net.Host` and `Net.Join` leave the room that the player is in, too (but in the room of an earlier lobby, the same
  `Net.Host` again changes nothing: call `Net.Leave()` first). When the host leaves, the lobby closes and the
  others are `Offline` with `Net.Why` "the lobby was closed". The code of no lobby, or of one that has started, ends as
  `Offline` with "lobby not found", and that of a full one with "lobby full".
- **Who is gone.** A program in a lobby asks about it all the time. One that the server has not heard from for 5 minutes
  (closed, crashed, or a web page unseen that long) is out of the lobby, and a lobby whose host it is closes.
- **Limits.** Quick play and started lobbies together may make 6 rooms a minute for one account, 3 at once, and started
  lobbies 24 a minute for one address, 12 at once. Joins that fail (a wrong code, a full lobby) are limited too: 10 a
  minute for one account and 30 for one address. Beyond a limit, `Net.Why` says "too many tries, wait a moment".

### Deleting the account

```csharp
// After the player said yes to "Delete your account and everything saved with it? This cannot be undone."
playing = false;   // first stop what calls Net.Connect, Net.Load or Net.Save by itself
Net.DeleteAccount(
    deleted: () => Log.Info("your account is deleted"),
    failed: why => Log.Warn($"your account may not be deleted: {why}"));
```

- **What it does.** The server removes the account's name, saved data, leaderboard rows and match history, the device
  forgets the account's secret, and the room or lobby is left. It signs in by itself, as `Net.Load` does, so it works
  with a room or without one.
- **Which server.** `--server` (`?server=`), else the `url` given to `Net.DeleteAccount`, else that of the last
  `Net.Connect`, `Net.Match`, `Net.Host` or `Net.Join`, else the one that `Net.Connect` would take: a game whose players
  pick their server names it, or connects first. No account is made only to be deleted: a device that has none there is
  told so by `failed`.
- **Ask first.** Nothing asks the player: a confirmation is the game's job. There is no undo.
- **What a game has to stop.** The next `Net.Connect`, `Net.Match`, `Net.Host`, `Net.Join`, `Net.Load`, `Net.Save`,
  `Net.Leaderboard` or `Net.MyScore` makes a new, empty account. A game that does one of these by itself (`Net.Connect`
  in `Tick`, an autosave, a board on its menu) stops that before it deletes, or it has a new account at once.
- **Other running copies.** A second copy that was signed in to the account (another browser tab) cannot bring it back:
  the server gives a deleted account's device no new account while the old one's access tokens would count
  (`session_ttl`, an hour unless set), and once the secret is removed the copy does not sign in again. Its calls fail
  until it connects anew or starts again.
- **Deleted by the operator.** A game whose account the operator deletes is told "the account of this device was
  deleted" for that hour, after which it makes a new one; `Net.DeleteAccount` on it answers that it is done.
- **When it fails** (no server, or the player is banned), `failed` says why. When the server was not reached, the
  account may be deleted all the same, as the answer can be lost on the way (the game asks once more before it gives
  up): asking again is safe. Loads, saves and leaderboards asked for while it is under way fail too.
- **Without the game.** Google Play also asks for a web page: what the server's operator can do for it, and what the
  server keeps, is in the [server guide](../docs/server.md#51-deleting-an-account).

### What is saved

A server with accounts keeps data for each player, for their next run and every room: a text under a key. The player's
program reads it and writes some keys of its own; a room reads and writes all of them.

```csharp
// The player's program, in a room or not: it signs in by itself.
Net.Load("settings", saved => volume = float.TryParse(saved, out var read) ? read : 1);   // null: nothing is saved
Net.Save("settings", "0.5", failed: why => Log.Warn(why));
```

A room keeps what counts for its players, and saves it only once it has read what was saved:

```csharp
// In a NetRoom.
readonly Dictionary<ulong, int> levels = [];

public override void Joined(NetPlayer player) =>
    Load(player, "progress", saved => levels[player.Id] = int.TryParse(saved, out var read) ? read : 1,
        failed: () => Kick(player, "your progress cannot be read"));

void LevelUp(NetPlayer player)
{
    if (!levels.ContainsKey(player.Id)) return;   // their level has not come yet
    Save(player, "progress", $"{++levels[player.Id]}");
}

public override void Left(NetPlayer player) => levels.Remove(player.Id);
```

- **Keys and values.** A key is 1 to 64 of `A-Z a-z 0-9 _ . -` (but not `.` or `..`), a value a text of at most 16 KiB,
  in a format of your own. What something else kept as other JSON comes back as that JSON. The last save wins.
- **Answers** come in a later tick, on the game thread. What cannot be read calls `failed` (with why, on the player's
  side; without a `failed`, a warning is logged) and never `loaded` with null, which means that nothing is saved: do
  not save defaults over progress that could not be read.
- **Who writes what.** A player's program may write only the keys that the server lets players write
  (`player_service.client_writable_keys`, as shipped `settings`); for another, `failed` says "only the server writes
  this key". What counts, such as progress or an inventory, the room keeps, so a changed program cannot write it.
- **In a room.** A player's loads are answered one after another, and fail after 15 seconds; a player who has left is
  told nothing, but what is saved in `Left` is kept. `Left` runs for everyone when the server stops, too, though not
  when it is killed or crashes, so save what must not get lost as it happens. A save goes out after the tick: a load
  right after it can still give the old value, so keep what matters in a field of the room as well.
- **The address** of `Net.Load` and `Net.Save` is that of the last `Net.Connect` or `Net.Match`, else the one that
  `Net.Connect` would take. A `ws://` address has no accounts: there they fail, and what a room saves belongs to whoever
  takes that name.

### Results and leaderboards

Only a room writes scores and results; its players read them. A changed player's program cannot write them, but it
can send a room any message as often as it likes, so check what you count (the arena counts one greeting a second of
each player).

```csharp
// In a NetRoom: everyone who raced, also those who left since, their points, and the end of the match.
readonly Dictionary<ulong, NetPlayer> racers = [];
readonly Dictionary<ulong, long> points = [];

public override void Joined(NetPlayer player)
{
    racers[player.Id] = player;
    points.TryAdd(player.Id, 0);
}

void Finish()
{
    // Those who left come behind those who stayed: leaving saves nobody from a loss.
    long Standing(ulong id) => Players.Any(player => player.Id == id) ? points[id] : -1;
    foreach (var (id, player) in racers) SubmitScore(player, "race.best", points[id]);
    // Equal points, equal place: two players of place 1 both win.
    EndMatch([.. racers.Values.Select(player => new NetResult(player, points[player.Id],
        1 + racers.Keys.Count(other => Standing(other) > Standing(player.Id))))]);
    Close("the race is over");
}
```

```csharp
// The player's program, in a room or not: it signs in by itself.
Net.Leaderboard("race.best", top => Log.Info(string.Join(", ", top.Select(row => $"{row.Rank}. {row.Name} {row.Score}"))));
Net.MyScore("race.best", mine => Log.Info(mine is { } row ? $"my best: {row.Score}, rank {row.Rank}" : "not on it yet"));
```

- **Boards.** A board is named as a key of saved data is (1 to 64 of `A-Z a-z 0-9 _ . -`), and keeps each player's
  highest score: a lower one changes nothing. A room sends only a score higher than those it submitted for the player
  before, and each of those is a database write: submit when a round ends or a player leaves. `Net.Leaderboard` gives
  the best 1 to 100 (10 unless said) as `NetScore(Rank, Name, Score, Me)`, players with one score sharing a rank;
  `Net.MyScore` gives the player's own row, or null. Like `Net.Load` they call `failed` on a `ws://` address, and on a
  server that takes players with only a name, what a room submits for them stands under a number.
- **The end of a match.** `EndMatch` records the results once for the room (a second call does nothing, and is logged)
  and rates the players with accounts (Elo), except in a lobby's room. Name everyone who played, also those who left, or
  leaving saves them from a loss. The players of `winningTeam` win; without one, those of `Place` 1 who are on no team (all, outside teams;
  several draw with each other), or else it is a draw. `Place` 0 means none. The room takes no new players from then
  on; those in it stay until `Close` or until they leave. For rounds in one room use `SubmitScore` instead. Results and
  scores go to the server's player service after the tick. A closing room takes no result once it has sent its players
  away, so none from the `Left` calls that follow: call `EndMatch` before `Close`, or in the same tick.
- **Open and Close.** A new room is open. While `Open` is false, quick play sends nobody there and nobody new is let
  in; those in it stay, and come back after a short drop (within 20 seconds). After `EndMatch`, `Close` or a server
  stop, setting it to true does nothing. `Close(why)` disconnects everyone with that reason, calls `Left` for each and
  removes the room; their games may `Net.Connect()` again, for another one.
- **Teams and ratings.** `TeamOf` is the team that a [match](#modes-and-matches) with `Teams` put the player on, from
  0; else -1. `RatingOf` is the account's rating when the player came (1500 for a new one, and on `ws://`), which
  `EndMatch` changes (not in a lobby's room) and `Net.Match` goes by.

### The server

A release has it for each desktop target: `space3d-dotnet-server-<system>.zip`, unpacked
into the game's `space3d` folder as in [the bundle](#the-bundle). It plays the game of the folder that it is given, such
as `bin/page/game` of `dotnet build`; without one, that of `page/game/` beside it (the page of the game, as in the
Docker image), or else of `game/` there:

```bash
dotnet build -c Release
space3d/server/linux-x64/Space3d.Server bin/page/game       # or space3d/server/win-x64/Space3d.Server.exe
```

From the repository, with Rust: `bash tools/build-engine.sh server` (once), `dotnet build src/Space3d.Server -c Release`,
then `dotnet artifacts/dotnet/bin/Space3d.Server/release/Space3d.Server.dll <folder with game.json and game.dll>`.

It is the engine's [dedicated server](../docs/design/game-server.md): settings from `--config <file>` and
`SPACE3D__SECTION__KEY`, `/healthz`, `/readyz`, `/metrics` and `POST /admin/v1/drain` on the admin address,
`healthcheck [--ready]` for containers. As shipped it is for developing: it listens on `127.0.0.1:7777` (the player
service and the rooms, `http://127.0.0.1:7777`; admin on `127.0.0.1:9090`), keeps guest accounts and their saved data
in `data/players.db` and also takes players with only a name (`ws://127.0.0.1:7777/play`). Where others reach it, it
does not start like that: on an address that other machines reach, behind a proxy named in
`SPACE3D__SECURITY__TRUSTED_PROXIES`, or with `SPACE3D__GAME__PUBLIC_URL` elsewhere while it takes a name alone. For
players elsewhere it wants `SPACE3D__ENV=production` and `SPACE3D__GAME__ALLOW_DEV_AUTH=false`, with two secrets ([put it online](#put-it-online);
the Docker image sets both settings). The page of the game is `bin/page`, for any web server, and the server can be
that: with `SPACE3D__GAME__WEB_DIR=bin/page` it serves the page at `/` (as shipped, <http://127.0.0.1:7777/>).

**A Docker image** of the server with the game is made from the Linux zip, without Rust or the .NET SDK in it:

```bash
docker build -f space3d/server/Dockerfile -t my-game-server .     # in the game's folder, after dotnet build -c Release
```

It listens on port 7777, where it serves the game's web page at `/` besides `/healthz` and `/readyz`; it has a health
check, drains and ends on SIGTERM, and is set for production ([put it online](#put-it-online)).

To play the sample, [samples/arena](samples/arena) (walk, greet with Space, a duel with M, friends by a code with H and
J; on a phone a finger walks, Hi greets and a button deletes the account), after `tools/build-engine.sh native` and
`server` and `tools/build-dotnet.sh`:

```bash
node tools/player.mjs win-x64 samples/arena             # use your desktop identifier
dotnet artifacts/dotnet/bin/Space3d.Server/release/Space3d.Server.dll artifacts/desktop/arena-win-x64/game
artifacts/desktop/arena-win-x64/arena.exe               # twice: two players, each with an account
```

On the web page instead (after `tools/build-engine.sh web` and `node tools/build-site.mjs`), with the server running:
`node tools/serve.mjs samples/arena`, then <http://localhost:4780/?name=alice> and `?name=bob` in two windows side by
side. `node tools/try-multiplayer.mjs` does this without windows, with two players whose keys are scripted: two desktop
players, or with `--web` the page in headless Chrome and a desktop player; with `--accounts` they join with guest
accounts, a second run loads what the first one saved and reads the board that the room wrote, and two desktop players
then look for a duel and gather in a lobby.

### Put it online

The image of the server runs as in production on port 7777; a proxy with TLS before it gives players `https://` and
`wss://`. It serves the game's web page too (the `bin/page` of the build, at `/`), so this one server is all there is to
host: no second web host and no CORS settings. It needs two secrets of its own, made once and kept with the host:

```bash
openssl rand -base64 32     # SPACE3D_KEYS=k1:<this>
openssl rand -hex 32        # SPACE3D_ADMIN_TOKENS
docker run -d --restart unless-stopped -p 127.0.0.1:7777:7777 -v game-data:/data \
  -e SPACE3D_KEYS=k1:... -e SPACE3D_ADMIN_TOKENS=... \
  -e SPACE3D__GAME__PUBLIC_URL=wss://game.example.com/play \
  -e 'SPACE3D__SECURITY__TRUSTED_PROXIES=["172.16.0.0/12"]' my-game-server
```

```text
# Caddyfile: TLS, WebSocket and X-Forwarded-For come with it; encode makes the page's files smaller
game.example.com {
    respond /internal/* 404
    encode zstd gzip
    reverse_proxy 127.0.0.1:7777
}
```

Players then open <https://game.example.com/>: the page joins the server it came from. The desktop program takes the
address from `<Space3dServer>https://game.example.com</Space3dServer>` in the game's project file, from
`Net.Connect("https://game.example.com")` or from `--server`. With `<Space3dServer>` set, the page takes it too, so open
the page at that address.

| Variable | What |
| --- | --- |
| `SPACE3D_KEYS` | `k1:` and 32 random bytes in base64. It signs sessions and tickets: who has it can be anyone |
| `SPACE3D_ADMIN_TOKENS` | For the admin address; 16 characters or more |
| `SPACE3D__GAME__PUBLIC_URL` | `wss://HOST/play`: where tickets send players. Without it they are sent to their own machine |
| `SPACE3D__SECURITY__TRUSTED_PROXIES` | Where the proxy connects from, such as `["172.16.0.0/12"]` for one on the Docker host |
| `SPACE3D__GAME__WEB_DIR` | The folder of the web page served at `/`: `/app/page` in the image. Empty: no page |
| `SPACE3D__PLAYER_SERVICE__CORS_ORIGINS` | For a web page on another origin than the server's, `["https://PAGE"]`: exact origins, `*` stops the server |

- **Another proxy** has to give the one port TLS, pass the WebSocket upgrade of `/play`, set `X-Forwarded-For`, wait
  more than 25 seconds for an answer and keep `/internal/` closed. Without trusted proxies all players count as the
  proxy's one address, which may hold 8 connections. Never trust `0.0.0.0/0` (players could then make up their
  address), and a private range only when nothing but the proxy reaches the port.
- **The page** is served with `Cache-Control: no-cache`: a browser asks each time whether a file is still the same, so
  a new build is taken at once. The files of a build are not compressed: the proxy does it (`encode` above), or put
  `.br` files beside them after each build, which the server sends to a browser that takes them (a build removes them:
  they are of the files before). Hidden files are not served, and those of `assets/` stay out of the build.
- **Not public:** the admin address stays inside the container (`127.0.0.1:9090`: drain, metrics, bans).
- **Data:** the accounts are in the volume `/data` (writable by user 1654). Back it up, and run one server only.
- **A leaked `SPACE3D_KEYS`** lets anyone be anyone: replace the value, and players sign in again by themselves. (To
  change a key that did not leak without a break, give `k2:<new>,k1:<old>` with `SPACE3D__SECURITY__SIGNING_KID=k2` and
  drop `k1` 30 days later: an old key counts while it is listed.)
- **Players get the whole game.dll**, rules of the room included: keep no keys or passwords in it.

To try the image on one Linux machine, without TLS or secrets, then open <http://127.0.0.1:7777/>:

```bash
docker run --rm --network host -e SPACE3D__ENV=dev -e SPACE3D__GAME__ALLOW_DEV_AUTH=true \
  -e SPACE3D__GAME__BIND=127.0.0.1:7777 -e SPACE3D__PLAYER_SERVICE__BIND=127.0.0.1:7777 my-game-server
```

### The limits

- **The server decides.** A player's own thing is predicted only by the `[Movement]` function, from its input, its pose
  and one `[Replicated]` struct; everything else arrives from the server a moment later.
- **No physics on the server.** Movement functions keep things where they may be themselves.
- **Flat state.** A `[Replicated]` struct has at most 256 bytes of numbers, bools, enums, vectors and `NetEntity`; the
  input 64; a message 4096, with `[MaxLength]` on its strings and arrays. A game has at most 24 replicated structs,
  32 messages and 8 movement functions. In a `[Movement]`, a `NetEntity` of the input is `NetEntity.None`.
- **What a player sends is theirs to choose.** A changed program can send any finite number, any value of an enum, and
  as a `NetEntity` any thing of the room, another player's too, or none: clamp what you use, check that the player may
  do that to that thing, and look first (`Exists`, `TryGet`). Texts and arrays keep to their `[MaxLength]`. A player's
  name has at most 32 characters, which can be 64 `char`s.
- **One build.** Server and client built from different declarations are refused at the handshake. What the numbers of
  an enum mean is not part of that check.
- **Order.** Messages of one type arrive in the order they were sent. Two types that arrive in the same tick are
  handled one type after the other, not in the order sent.
- **Not too many messages.** The server takes 30 a second from a player, and up to twice that at once
  (`SPACE3D__LIMITS__MESSAGES_PER_SEC`). The rest are dropped, and a player who keeps on is put out. Messages sent at
  once travel together: more than 16 KiB or some 60 of them are lost, or the connection is. What is held down belongs
  in the input; a press that counts once (`Input.Pressed`) in a message, for the server repeats an input that is late.
- **Rooms run at the same time**, on several threads: keep a room's things in its fields, not in statics. An exception
  in a room or a movement, also one that what a player sends brings about, is logged and the engine starts the room
  again, empty; its players are disconnected. The third time within five minutes, the room is closed instead. Rooms
  are not saved. A loop or a recursion that never ends is another matter: the first stops the rooms of its thread, the
  second ends the server.
- **Guest accounts only.** No passwords or recovery, and no lobbies from C# yet: friends cannot choose to be in one
  room, or on one team.
- **Not yet:** lag compensation, interest management and phones. With `--watch`, a change of what is shared asks for a
  new start of the player, a page with `?live` loads again, and the server has to be started again with the new dll in
  any case.

## Tests

```bash
bash tools/build-engine.sh native                                          # the engine as a native library, once
bash tools/build-engine.sh server                                          # the multiplayer server, once
"${SPACE3D_DOTNET:-dotnet}" run --project tests/Space3d.Tests -c Release   # C# games on the real engine
cargo test -p space3d-dotnet-bridge-tests                                  # layout, rows, scene files, phones
cargo test -p space3d-dotnet-growth-tests                                  # what is left when things come and go
cargo test -p space3d-dotnet-server-tests                                  # the multiplayer server
cargo test -p space3d-dotnet-client-tests                                  # the client in the player
cargo test -p space3d-dotnet-online-tests                                  # accounts, joining, saved data, boards
bash tools/check-drift.sh                                                  # a field moved only in Rust is noticed
node tools/play.mjs                                                        # plays in a headless Chrome, with pictures
node tools/try-player.mjs                                                  # the desktop player, without a window
node tools/try-multiplayer.mjs                                             # server and two players, without a window
node tools/try-multiplayer.mjs --web                                       # the page and a desktop player together
node tools/try-multiplayer.mjs --accounts                                  # the same with guest accounts
node tools/try-image.mjs                                                   # the server's Docker image (Linux)
```

A game is tested without a window, tick by tick, and the same input gives the same end:
[templates/basic/tests](templates/basic/tests/Program.cs) shows how.

What is slow to make (a generated level, compiled text, a settled state) is made once: `Prepared<T>` of
`Space3d.Testing` once per process, `Snapshot.GetOrBuild` once for many processes. `space3d test guide` shows both and
the usual mistakes.

## The bundle

`bash tools/bundle.sh` makes, in `artifacts/bundle`, what a release offers to those who do not want to build Rust
(on a PC, the parts for its own system):

| File | What is in it |
| --- | --- |
| `space3d-dotnet-web.tar.zst` | `page/` (loader, engine, trimmed .NET), `references/` (what a game is compiled against), `game.props` (how), `template/`, licences, `bundle.json` |
| `space3d-runtime-<system>.zip` | Rust SDK and the desktop runtime under `bin/` |
| `space3d-dotnet-<system>.zip` | `native/`: the same engine under `runtime/`, `Space3d.Testing.dll`, `test.props`, `bundle.json` |
| `space3d-dotnet-player-<system>.zip` | `player/<system>/`: the desktop player with .NET and the engine library, licences, `bundle.json` |
| `space3d-dotnet-server-<system>.zip` | `server/<system>/`: the server of multiplayer games, as the player; for Linux also `server/Dockerfile` |
| `space3d-dotnet-android.zip` | `android/`: the engine's libraries, the dlls, `MainActivity.cs`; `android.props` (how), `template/`. Made by `bash tools/bundle.sh android` |
| `space3d-dotnet-ios.zip` | `ios/`: the engine as an XCFramework, the dlls, `Program.cs`; `ios.props` (how), `template/`. Made by `bash tools/bundle.sh ios`, on a Mac |
| `space3d-dotnet-SHA256SUMS` | The sums of the others |

`bundle.json` holds the version, the hash of the memory layout, the commit, the tools and the sum of each file. **Files of
different bundles do not belong together.** A game compiled for one bundle has to be compiled again for the next.

Releases after 0.2.0 get these files. A new game from them, on a computer with the .NET SDK only:

```bash
mkdir -p my-game/space3d && cd my-game
tar -xf ../space3d-dotnet-web.tar.zst -C space3d       # needs zstd; the tar.exe of Windows 11 has it
unzip -q ../space3d-dotnet-linux-x64.zip -d space3d    # for the tests: the one of your system
cp -r space3d/template/. .
dotnet build                                           # the finished page: bin/page
dotnet run --file serve.cs                             # play at http://localhost:4790/
dotnet run --project tests                             # plays it without a window
```

For the program of the game, unpack `space3d-dotnet-player-<system>.zip` into `space3d` too ([on the
desktop](#on-the-desktop)), and for the server of a multiplayer game `space3d-dotnet-server-<system>.zip`
([the server](#the-server)).

On Linux the tests need three libraries of the system: `libasound2 libudev1 libdbus-1-3` (on Ubuntu 24.04 `libasound2t64`).
The page needs none of them. `bin/page` is plain files for any web server, the game's own server too
([put it online](#put-it-online)). Compress them there (brotli makes the page about a third of its size).
`bash tools/try-bundle.sh` does the steps above with the files in `artifacts/bundle`, plays the program without a window
and the page in headless Chrome.

## Where things are

| Folder | What |
| --- | --- |
| `../crates/space3d-dotnet-wire` | The memory both halves share: the only place where it is written by hand |
| `../crates/space3d-dotnet-gen` | Makes `Wire.g.cs`, `wire.g.js` and `docs/wire.md` from it |
| `../crates/space3d-dotnet-rows`, `-scenes`, `-host` | Slots and rows; scene files; the plugin with loop, commands and calls |
| `../crates/space3d-dotnet-bounds`, `-files` | The box around a model file; the files of a game |
| `../crates/space3d-dotnet-buttons` | The buttons on a game's screen: where they stand, what presses them, how they look |
| `../crates/space3d-dotnet-web`, `-native` | The two shells of the engine: browser module, native library |
| `../crates/space3d-dotnet-window` | The window around the bridge, for the player |
| `../crates/space3d-dotnet-bridge-tests`, `-growth-tests` | The Rust tests of these |
| `../crates/space3d-dotnet-schema`, `-server`, `-server-tests` | Multiplayer: the protocol, the server, their tests |
| `../crates/space3d-dotnet-client`, `-client-tests` | Multiplayer: the client in the desktop player and the page, and its tests |
| `../crates/space3d-dotnet-online`, `-online-tests` | Multiplayer: guest accounts, quick play and matches, and their tests |
| `../crates/space3d-dotnet-steer-bench` | The bench's steering in Rust, for `tools/measure/steer.mjs` and `native.mjs` |
| `../crates/space3d-dotnet-scene-bench` | The bench scene as a game in Rust, for `tools/measure/native.mjs` |
| `src/Space3d` | What games use. Knows no platform |
| `src/Space3d.Browser` | .NET for the browser, trimmed by `games-may-use.xml`. The only project that knows the browser |
| `src/Space3d.Testing` | `TestGame`: a game without a window |
| `src/Space3d.Hosting` | `GameHost`: one game in the engine's window, for the desktop player and the apps of phones |
| `src/Space3d.Player` | The desktop player: the game's dll and files from a folder, `--watch`, scripted keys |
| `src/Space3d.iOS` | The first proof of iOS: Gem Hunt as an app; `src/Space3d.Hosting.iOS` is `GameHost` built for iOS |
| `src/Space3d.Server` | The server of a multiplayer game: loads its dll into the engine's server |
| `samples/roll-and-collect` | The sample: one C# file, two scene files, one sound |
| `samples/arena` | The multiplayer sample: shared, server and player C# files, two scene files |
| `templates/basic` | What a new game starts from |
| `web` | The page: loads both modules, compares their hash, copies the blocks |
| `tools/Space3d.Compile` | The compile service: text in, dll or messages out, without MSBuild and without running the game |
| `tools/bundle.sh`, `tools/bundle` | The files for others, and how a game and its tests are compiled with them |
| `tools/player.mjs`, `tools/try-player.mjs` | Makes the desktop player of a system, and a game's program; checks them |
| `tools/gameserver.mjs` | Makes the server of multiplayer games for a system |
| `tools/try-multiplayer.mjs`, `tools/try-image.mjs` | Check a multiplayer game end to end (desktop and page), and the server's Docker image |
| `tools/check-apk.sh`, `tools/try-android.mjs` | Check an Android APK, and play the template's app on an emulator |
| `tools/check-app.sh`, `tools/try-ios.mjs` | Check an iOS app, and play the template's app on a simulator |
| `tools/measure` | The measurements of `docs/PROOF.md` |
| `tools/Space3d.Measure` | Times ticks on desktop .NET, for `tools/measure/native.mjs` |
| `artifacts` | Everything that is built, not in git. Several GB with the cargo folder of the prebuilt engine |

After a change of `space3d-dotnet-wire` run `cargo run -p space3d-dotnet-gen` and build all parts again; CI fails when the
made files are older than the layout. The version is that of the engine, taken from the workspace's `Cargo.toml`.
