# How to write an issue

Issues are how you report a bug, ask for a feature or share what you've found out about the game's files. A good issue gets fixed faster. This page shows what to put in one.

[Open a new issue](../../../issues/new/choose) and pick a form: **Bug report**, **Feature request** or **Finding**. Each form asks for the details described below, so you can fill it in step by step. The templates further down show the same fields as text.

## Before you open one

- **Search first.** Look through the [open and closed issues](../../../issues?q=is%3Aissue) to see whether someone has already reported it. If so, add what you know to that issue instead of opening a new one.
- **Check the known gaps.** Some things are already known not to work, such as missing song titles and The Vault's logo. They're listed under [Known gaps](../README.md#known-gaps) in the README.
- **Try the latest version.** Download the newest `RadioPlayer.exe` from [Releases](../../../releases) and check that the problem is still there.
- **One problem per issue.** If you've found two things, open two issues.

## Never post game content

**Don't attach or paste anything from the game.** That means:

- audio clips or recordings, even short ones
- logos, covers, textures, or screenshots of them
- lyrics or transcripts of dialogue
- game files, or files from your `library/` folder

Describe the content instead, by its station folder, track ID or file name. Issues that contain game content will be edited or closed.

A screenshot of the player is fine if it helps, as long as no logo or cover art is visible.

## Choosing a title

The title should say what's wrong in a few words, so it can be found later.

| Good | Not so good |
|---|---|
| Extraction stops at step 6 with "not enough disk space" when 20 GB are free | Extraction broken |
| DJ talks over the wrong song on Flash FM | Radio bug |
| Podcast progress isn't saved in Firefox | Doesn't work |
| Add a volume shortcut key | Suggestion |

## Reporting a bug

Copy this into your issue and fill it in:

````markdown
**What happened**
<!-- What did you see? Include the exact error message if there was one. -->

**What I expected**
<!-- What should have happened? -->

**Steps to reproduce**
1.
2.
3.

**Version**
<!-- The RadioPlayer.exe release, e.g. v1.2.0, or the commit if you run from source -->

**Game files**
<!-- Paste the output of: RadioPlayer.exe --extract --check-game "<your game folder>" -->
```
paste here
```

**Browser**
<!-- e.g. Chrome 140, Firefox 145. Only needed for playback problems. -->

**Log**
<!-- For an extraction problem: the end of the log the player shows. -->
```
paste here
```
````

### What each part is for

- **Steps to reproduce** are the most useful part. Write them so that someone else can follow them and see the same problem.
- **Game files** tells us whether you have the supported build of the game. Many extraction problems come from a different game version. Run this in the folder where `RadioPlayer.exe` is:

  ```powershell
  .\RadioPlayer.exe --extract --check-game "D:\Games\GTA VI"
  ```

- **Log:** for an extraction problem, copy the end of the log that the player shows when it fails. You can remove your user name from the paths.
- **For a problem with one track,** give the station and the track number the player shows, and roughly where in the track it happens.

## Asking for a feature

Copy this into your issue and fill it in:

```markdown
**What I'd like**
<!-- Describe the feature. -->

**Why**
<!-- What would it let you do? What's hard to do now? -->

**Ideas for how it could work**
<!-- Optional: how it might look or behave. -->
```

Explain the problem you want solved, not only the solution. There may be a simpler way to do it.

## Sharing a finding

If you've worked something out about the game's files, such as a song title, a station name, a texture codec or how something is scheduled, open an issue with:

- **What you found:** for a song title, the station, the track number, the title and the artist
- **How you know:** how you confirmed it. For a song title, say that you matched it by ear and that it's in the station's credits.
- **Where it applies:** file names, offsets or track IDs

Leave out lyrics and transcripts. A short description of how you matched it is enough.

## After you've opened it

- **Watch for questions.** We may ask for more details. An issue with no reply for a few weeks may be closed.
- **Add to it** if you find out more, such as a workaround or another way to make the problem happen.
- **Close it yourself** if the problem goes away or you find the cause was something else, and say what it was.
- **Want to fix it yourself?** Say so in the issue, then read [CONTRIBUTING.md](../CONTRIBUTING.md).
