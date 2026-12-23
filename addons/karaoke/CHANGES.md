# Karaoke

## 1.4.0

**Skip instrumental** jumps over the parts without lyrics. It appears above the bar at the bottom while nobody sings: in the song's beginning and in a solo it goes to four seconds before the next line, so there is time to read it, and after the last line it goes to the score. The score stays the same, since there is nothing to sing in these parts. In a song without synced lyrics it goes by the notes to sing. It is not shown where it would save less than three seconds.

It needs Universal Music Player 2.47.0 or later.

## 1.3.0

The notes to sing are the singer's. Guitar solos and other instruments that sound like a voice were shown as notes too, most of all in songs without synced lyrics and right after a line. Karaoke now listens to what sings and what plays, and leaves out what is not the singer. In 84 songs whose singer was also recorded alone, about four fifths of the instruments' notes are gone and 97 in 100 of the sung ones stay, so a part of a solo can still slip through, and a very quiet or unusual voice can lose a note. Preparing a song takes a few seconds longer.

A note you sing right in part now counts whole: its bar lights up in full at once, and it is worth the whole note in the score. Sliding past a note's height is not enough.

Lyrics whose times are wrong are put right for singing, without changing the .lrc file. Lines that come too early or too late move to where the singer begins, up to 20 seconds, also when only a part of the song is off; in 28 songs with measured times, files shifted by up to 7 seconds were put right in 26, and right files stayed as they were. A verse that the file repeats by mistake, squeezed into a few seconds, is left out, and the lines after it go to where they are sung. Where the singer is heard almost without a pause, the times stay as the file has them.

It also carries YAMNet, a small network by Google that names sounds (Apache License 2.0, in `NOTICES.txt`); it runs on your computer. It needs Universal Music Player 2.47.0 or later.

## 1.2.0

Karaoke has a screen of its own that fills the window, with its own look and buttons: choosing the song (with covers and a search field), singing, and the score. **Back to the player** at the top right, or Esc, closes it, and **Choose a song** brings the list back at any time.

**Original singer** leaves the song as it is, with its singer; the notes, the lyrics and your score work as before. The slider beside it still sets how much of the singer stays when it is off. The microphone, how loud you hear yourself and the background are under **Mic and background**. With the original singer on, headphones matter even more, or the microphone hears the song's singer and scores that.

It needs Universal Music Player 2.47.0 or later.

## 1.1.0

Karaoke opens by itself, without a song playing: click **Karaoke** in the player's sidebar or on its Library page and choose the song on the karaoke screen, from the list of your songs with its search box. **Choose a song** in the bar below takes you back to the list at any time, also from the score, and **Back** goes on where you were. A song's menu still has **Add-ons ▸ Sing (karaoke)**, which sings several chosen songs one after the other. It needs Universal Music Player 2.46.0 or later.

Fixed: **Sing again** on the score could show an empty score instead of starting the song again.

## 1.0.1

The line of your own voice on the pitch bar is drawn calmly: the trembling and the small waves of a voice no longer show in it, and it still steps from note to note. The score, vibrato and the other techniques are heard as before.

## 1.0.0

The first version. Right-click a song and choose **Add-ons ▸ Sing (karaoke)**: the singer is taken out of the song, its synced lyrics fill with colour with the readings of the kanji above them, the notes to sing scroll by with your own voice over them, and at the end your singing gets a score out of 100. Scoops (しゃくり), kobushi (こぶし), falls (フォール) and vibrato (ビブラート) are counted. The key, the original singer's volume, the microphone and the background (the song's cover, a picture or a video) can be chosen.

Use headphones, or the microphone hears the speakers too. The microphone's sound stays on your computer and is not saved. The times of the words within a line, the readings and the notes are worked out from the recording, so some are not exact. It needs Universal Music Player 2.44.0 or later on a computer.

It carries Spleeter's network by Deezer (MIT License) and the readings of the IPA dictionary (mecab-ipadic, Nara Institute of Science and Technology); their licences are in `NOTICES.txt` beside the source and inside the file.
