# Karaoke

## 1.10.0

**Sing on your phone.** Karaoke now runs on an Android phone by itself, without a computer. Install it there under **Settings → Add-ons → Browse add-ons…** and open **Karaoke** on the Library page. The first time, Android asks whether the player may use the microphone.

- It has what the computer has: the notes with your voice on them, the lyrics with their readings, the key, the original singer, **Skip instrumental**, reservations, your score and **Your scores**. The screen fits a phone that is held upright and one on its side.
- **You need no headphones.** Without them the microphone also hears the song from the phone's own loudspeaker. Karaoke takes the song out again, so only your voice counts. Headphones are still best when the song is loud.
- The phone prepares each song before you sing it, which takes longer than on a computer. A song that you reserve is prepared while you sing the one before it.
- While your computer's library is in use on the phone, you can sing its songs too.
- The microphone's sound never leaves the phone, and Karaoke listens only while its screen is open.

You cannot hear your own voice from the phone, and there is no video or picture of your own behind the lyrics there.

**On a computer too:** the display stays on while you sing (with the player 2.53.0 or later), a song that has just been chosen shows its own length from the beginning, the notes move evenly and your voice stays in its place where headphones or speakers take the song in large pieces, as wireless ones do, and Karaoke takes about 110 MB less memory once a song is prepared.

Singing on a phone needs the Android app 1.17.0 or later.

## 1.9.0

**Your phone is the remote.** Every phone or computer that is paired with the player can work Karaoke on your computer, also several at the same time. On the phone, open Universal Music Player: **Karaoke** is on its Library page while the computer's library is in use, and in the **⋯** menu beside the computer on its **Network** page. A phone without the app opens the address that the player shows under **Settings → Network** in its browser.

- **Now singing** has the key, **Skip instrumental**, the original singer and how loud it is, your own voice, play and pause, the place in the song, **Sing again** and **Finish and score**, and then your score.
- **Songs** has your library with a search field. **+** reserves a song; a tap on the song offers **Sing now**, **Sing next** and **Reserve**.
- **Reservations** shows the songs that wait.

You still sing into the computer's microphone.

**Reserve the next songs**, as on a karaoke machine in Japan. **+** beside a song on the phone, or **Reserve** in the list on the computer, reserves it, also while somebody sings. **Reservations** shows the songs in their order and who reserved them. There you can move a song up or take it out, or take out all of them.

**No waiting between songs.** The next reserved song is prepared while the one before it is sung. It begins by itself 15 seconds after the score, or at once with **Next song**. It waits while you look for a song or at your scores.

**Fixed:** turning the add-on off within a moment of opening its screen could close the player.

The remote needs Universal Music Player 2.60.0 or later on the computer, and the Android app 1.16.0 or later on the phone. The rest works from 2.50.0 on.

## 1.8.0

**A song's own music video plays while you sing.** Give the song a video in the player (a right-click on **Watch Music Video** on Now Playing, then **Music Video File…** or **Music Video Address…**), and Karaoke shows it without its sound. It goes along with the song, also after a jump or a pause, and begins again when it is shorter than the song.

- A video file from your computer fills the whole screen behind the notes and the lyrics.
- A video from YouTube or another page gets a large place between the notes and the lyrics, because YouTube does not allow anything to be drawn over its videos. The notes, the counters and the lyrics move together to make room for it. This works on Windows and on a Mac. Such a video needs a moment to open, and the song begins after that, so no line is lost.

A song without a video of its own looks as before, also with the background that you chose for all songs. The song's name and the buttons at the top are now easier to read over a bright picture or video, and so are the words in the empty search box when the player has a light theme.

It needs Universal Music Player 2.50.0 or later, and 2.57.0 or later for the videos.

## 1.7.0

**Your scores are kept.** The score of every song you finish is saved on this computer, from this version on.

- In the list of songs, a song that you have sung to its end shows your best score. A click on it opens all scores of that song, with the date, the time and the key you sang in.
- After a song, the result tells whether it is a new best, what your best was before, and what you got the last time. **Your scores** shows them all there too.
- A song that you end early with **Finish and score** is kept with the moment at which it ended, but it is never your best score. A song in which the microphone heard nothing is not kept.
- A song that is renamed or moved to another folder keeps its scores.

The scores are in the file `scores.jsonl` in the folder `data/ump.karaoke` of the player's add-ons folder. It is a text file with one line for each song you sang, the newest one last. It stays when the add-on is updated or removed, and nothing of it leaves the computer. Scores from before this version were not kept, so they cannot be shown.

It needs Universal Music Player 2.50.0 or later.

## 1.6.3

**The words light up when they are sung.** A line began where a rough check first noticed the singer, and that check can wake up half a second late, so "Don't you notice how" began after it was sung. And a long held word pulled the words behind it away from the singer, as in "Yes, my love to you". The add-on now listens for every letter of a line (in Japanese for every kana, by the reading), and each one gets the moment at which its beginning is heard best, all of them in their order. In 28 songs with measured word times and usual lyrics files, 88 % of the words are now within a tenth of a second of the singer (1.6.2: 78 %), and 89 % of the first words of the lines (1.6.2: 70 %). In 23 Japanese songs it is 78 % of the words (1.6.2: 67 %). The picture, which was a few frames behind the sound, now keeps step with it.

**Bars only from the singer.**

- A held note could drop by an octave in the middle, because the chord behind the singer was taken for the voice. It looked as if the bar followed the bass. It now stays at the singer's height.
- A bar ends when the voice has died away, and its echo gives none.
- What is not clear enough to be the singer, an effect or an instrument that was left in the voice, gives no bar. Where no syllable begins it has to be clearer.
- A held note is one bar, also where it trembles or is not clear for a moment. A new bar at the same height begins where a new syllable does.
- A word that only slides from one height to another had no bar; now it has one.

In the 28 songs, the bars with no word near them are down from 24 to 14 seconds of 43 minutes. In 78 parts of other songs, of which there is a recording of the singer alone, the bars at a wrong height are down from 213 to 180 seconds of 37 minutes.

The score is counted as before. The original singers of 28 songs, singing their own song, get 95 % of their notes (before 94 %).

It needs Universal Music Player 2.50.0 or later.

## 1.6.2

**Lines that began late begin with the singer again.** 1.6.1 could leave out the first words of a line, and their bars, when they were sung well before the time in the lyrics file and the singer rested after them, as in "To you... yes, my love to you" at the beginning of a song. The words of such a line are now looked for at both places, and the line begins where they are really heard.

**Japanese lines no longer begin too early.** Where the last word before was held, the next line could begin with it, a second or more before its own first word. This was so in the versions before 1.6.1 too.

**The last words of a line stay where they are sung.** A comma could draw them into a later pause, and words that are sung after the stretch that was listened to were put at its end.

In 28 songs with measured word times, 93 % of the lines now begin within 0.2 seconds of the singer (1.6.1: 91 %), and 81 % when the lyrics file itself is up to 0.8 seconds late (1.6.1: 79 %). The score is counted as before.

It needs Universal Music Player 2.50.0 or later.

## 1.6.1

**The words are right after a part without lyrics.** After **Skip instrumental** the lyrics could run beside the singer for a line or two. The skip itself was exact; the lyrics file had those lines up to about 0.8 of a second late, so their first word was looked for after it had been sung. The add-on now sees that the first words of a line are missing there and looks for them a little earlier, but never in the line before. A word that is only heard before the line's time, although there is room for it after that, no longer pulls the line forward, and a line after a silence begins when the voice does. Your lyrics file is not changed.

**No bars where there are no words.** Each line now ends with its last word: what follows it, a choir, an instrument or an "ooh" that is not in the lyrics, gives no bars to sing any more. A held last word keeps its bars for as long as it is held. In 28 songs with measured word times, the bars with no word near them are down from 64 to 24 seconds of 45 minutes, and most of these are held words.

**Your voice is heard better.** The original singers of 28 songs, singing their own song, now get 92 % of their notes, before it was 87 %. With noise in the room it is 92 % too (before 88 %), and with the music from the speakers in the microphone 90 % (before 84 %). In 54 other songs it is 92 % as well.

- Where two voices sing at once, or a choir, the microphone now follows both, and the one that is on the bar counts.
- A quiet or rough voice is heard sooner.
- A bar whose height is uncertain, because the singer raps or shouts there or an instrument is in the way, counts little in your score. The add-on now also knows this from how clear the tone of the singer is.

The same voices a little out of tune get 90 points on average (before 86), clearly out of tune 83 (before 78), and the wrong song still 8.

It needs Universal Music Player 2.50.0 or later.

## 1.6.0

**Your voice is heard better.** This was the main reason why the judging felt strict. The add-on found the height of your voice with a method that needs a clear voice in a quiet room; where a voice was breathy, the room noisy or the music in the microphone, it heard nothing for a part of the time, and the bars stayed dark although you sang them right. The microphone now goes through the same small network that reads the melody of the song (SwiftF0). The original singers of 28 songs, singing their own song, now get 87 % of their notes, before it was 69 %. With noise in the room it is 88 % (before 63 %), and with the music from the speakers in the microphone 84 % (before 54 %). A part of a processor core (about a tenth) works for this while you sing. The sound still stays on this computer.

**The score is closer to that of a karaoke machine.** The makers of the machines do not publish how they count, so this follows what is known about them: most people get about 80.

- A near miss earns a part of the points. Up to about 0.85 of a semitone beside a note all of it counts, as before; from there it is less and less, up to 1.85 semitones. A bar still turns gold only where you sing it.
- Where it is not certain which note the singer of the song sings, for example behind a choir or a guitar, the note counts less in your score.
- The points for timing, steadiness, expression and technique are lost only when less than about six of ten notes are met, so a wrong song still gets less than 10 points on average, and one note held throughout about 10 to 30.
- Timing is full marks when it is as good as that of the song's own singer.

The original singers of the 28 songs now get 88 points on average (before 73), the same voices a little out of tune 86 (before 71), and clearly out of tune 78 (before 63).

**The search for a song keeps what you typed.** After a song, or when you come back to Karaoke, the words are still in the search box and the same songs in the list. They were gone each time.

It needs Universal Music Player 2.50.0 or later.

## 1.5.1

**The judging is gentler.** A note now counts when your voice is within about 0.85 of a semitone of it, before 0.6, and seven tenths of a note are enough for all of its points, before nine tenths. When you begin a note may differ a little more, too. The bars are a little thicker, so your line still touches a bar exactly where it counts, and a bar still turns gold only where you sing it. A trained singer who recorded five songs a second time now gets 88 % of the notes and a score of 89; before, it was 77 % and 81. Singing on one note throughout still scores about 16, and the wrong song about 12.

**The bars follow the melody more calmly.** A short slide into a note or a turn inside one is no bar of its own any more; it belongs to the note beside it. Where wind chimes, a guitar or another sound is louder than the singer for a moment, the bars stay with the singer: in 28 songs, short stray bars far above or below the melody are down from 170 to 61. A song that does not agree with itself on a tuning no longer moves all bars by a part of a semitone.

**The beginning of a song.**

- A song that begins with singing is counted in: its first notes and words show, 3, 2, 1, and then it plays. Press play to begin at once.
- When the lyrics file has a line up to about two and a half seconds late, its first words and bars are no longer lost: the line is looked for from where the singer begins the phrase.
- Lines that only say who wrote the song (作詞：…, Written by …) are not shown as words to sing.
- The delay of your microphone is known sooner, so the first lines are judged with it.

It needs Universal Music Player 2.50.0 or later.

## 1.5.0

**The lyrics fill with colour when the words are sung.** Until now the add-on knew only when a line begins and laid its words over the time the singer is heard, so a word could fill with colour half a second late or early. It now looks for each word in the singer's voice with a small network made for speech (Whisper by OpenAI), which gets the words from the lyrics file and only says when each one is sung. In 28 songs in English, French, German and Spanish with measured word times, 90 of 100 words now begin within 0.2 seconds of the singer; before it was 57. In Japanese singing it is 81 of 100 sounds, before 36. A line whose time in the file is early or late now begins where its first word is sung. Word times in the .lrc file are used as they are, and the file is not changed. Everything stays on your computer. Preparing a song takes about half as long again.

**Audio and background** (before: Mic and background) now has the microphones on the left and the outputs on the right, so you can change where you sing into and where the sound comes out while a song plays. The output is the player's own setting (**Settings → Playback → Output device**), so the music stays on it when you leave the karaoke screen, and **My voice** comes out of the same speakers or headphones as the music. An ASIO output cannot take your voice as well; it then comes out of the computer's own output.

It needs Universal Music Player 2.50.0 or later, and its file is larger than before (about 106 MB instead of 49 MB), because the network is inside it.

## 1.4.1

Bars no longer go missing where several voices sing. In a chorus, with a doubled voice, or with a guitar left in the singer's part, the add-on found no single pitch, so whole lines had next to no bars to sing. It now reads the pitch with a small network made for singing (SwiftF0). In 28 songs in four languages, 245 of 1,222 sung lines had next to no bars; now it is 25. The bars are as accurate as before, and guitars get no more of them. A line that would still have next to none is looked at again with less doubt; in such lines about one bar in five is off, so a hoarse or shouted line can show a wrong note.

It needs Universal Music Player 2.47.0 or later.

## 1.4.0

**Skip instrumental** jumps over the parts without lyrics. It appears above the bar at the bottom while nobody sings: in the song's beginning and in a solo it goes to four seconds before the next line, so there is time to read it, and after the last line it goes to the score. The score stays the same, since there is nothing to sing in these parts. In a song without synced lyrics it goes by the notes to sing. It is not shown where it would save less than three seconds.

A bar turns gold only where your line is on it, and only that part counts in the score. Since 1.3.0 a short part sung right lit up the whole bar, even past the yellow line, and a voice almost a semitone off still counted. Now your line has to lie on the bar (about half a semitone to each side), gold never runs ahead of the song, and the parts you missed stay grey. Nine tenths of a note are enough for all of its points, since a voice takes a moment to arrive. Scores are therefore lower than in 1.3.0 for the same singing: the singers of eight songs score 83 to 96 with their own recordings, and at most 13 a semitone too high.

The words no longer fill with colour late inside a line. A singer often holds the last sound of a line, and the words before it were spread over that time as well; now the last word gets it. In 28 songs with measured word times, the words came 0.15 seconds late in the middle and are now within 0.03. A single word can still be early or late, since the times inside a line are estimated. Word times in the .lrc file are used as they are.

**Keep the voice natural** holds the sound of the original singer's voice when you change the key, so it no longer gets thin in a higher key or dark in a lower one; only the melody moves. It is on at first. Its switch appears above **Key** while the key is changed and the original singer is heard, and it is in the add-on's settings.

**My voice** no longer keeps the microphone from being heard. Where the output could not be opened for your voice, for example because the player has it for itself in exclusive mode, the microphone waited for it again and again, and nothing you sang arrived. The two are now apart, and **Mic and background** says when your voice cannot come out of the output.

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
