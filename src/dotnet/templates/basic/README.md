# Gem Hunt

A small Space3d game in C# to start from. Roll to every gem, then through the gate: arrow keys, WASD or a finger.
The button at the top right pauses, as P and Esc do; a phone also pauses the game when its player turns to another app.

You need the .NET SDK 11, and the Space3d bundle of one release unpacked in the folder `space3d` here (or anywhere, with
its place in `SPACE3D_BUNDLE`).

```bash
dotnet build                  # makes bin/page, a finished web page
dotnet run --file serve.cs    # play at http://localhost:4790/
dotnet run --project tests    # plays the game without a window
```

With the desktop player of the release (`space3d-dotnet-player-<system>.zip`) unpacked into `space3d` too,
`dotnet build` also makes the game as a program: `bin/desktop/<system>/Gem Hunt` (`.exe` on Windows). With `--watch` it
starts each new build at once. To ship it, `dotnet build -c Release` and zip that folder.

With the Android part (`space3d-dotnet-android.zip`) unpacked into `space3d` too, `dotnet publish android -c Release`
makes an app for Android phones, `android/bin/Release/net11.0-android/publish/com.example.gemhunt-Signed.apk`. It needs
a JDK 21, an Android SDK and, once, `dotnet workload install android --version 11.0.101.2`. The app's ID, title and
version are in `android/Game.Android.csproj`. A first version: no phone has run it yet.

On Linux the tests need `libasound2`, `libudev1` and `libdbus-1-3` from the system; the page needs nothing.

- `src/Game.cs` has the rules, one class for each kind of thing. Run `dotnet build` and load the page again to see a change.
- `assets/scene.ron` is the start: every thing with its place, look and body. `"Player": {"Speed": 7.0}` gives a thing the
  class `Player` and sets its field. `gem.ron` and `tile.ron` are things that the game makes with `Spawn`.
- `tests/Program.cs` presses keys and looks at what happens.
- `bin/page` can be put on any web server as it is. Make it with `dotnet build -c Release`: then it says nothing of where
  the sources lie on your computer.
