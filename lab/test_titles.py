from pathlib import Path
import subprocess as sp
import tempfile
import unittest

from replay import BIN, FF
import titles


def picture(banner=(), room='', items=(), card=()):
    return dict(banner=list(banner), room=[room] if room else [], list=list(items), card=list(card))


def clip(*parts):
    """(number of samples, picture) pairs with two samples a second."""
    return [p for count, p in parts for _ in range(count)]


class TitlesTest(unittest.TestCase):
    def test_words_go_to_their_area_in_reading_order(self):
        rows = titles.areas([[300, 1000, 80, 20, 'Kill'], [200, 1002, 60, 20, '+100'], [900, 100, 90, 40, 'WON'],
                             [700, 104, 90, 40, 'ROUND'], [700, 790, 60, 20, '2F'], [900, 1100, 60, 20, 'WATCHING']])
        self.assertEqual(rows, dict(banner=['ROUND WON'], room=['2F'], list=['+100 Kill'], card=['WATCHING']))

    def test_misread_letters_still_match_but_other_words_do_not(self):
        for text, wanted in [('SHO ON GOAL +10', 'SHOT ON GOAL'), ('AERIAL GOAL: +20', 'AERIAL GOAL'),
                             ('HAT TRICK +25', 'HAT TRICK'), ('GOAL +1ØØ', 'GOAL'), ('COMPETITIVE', None),
                             ('OSLEA SCORED!', None), ('', None)]:
            self.assertEqual(titles.phrase(text, titles.SOCCER), wanted, text)
        self.assertEqual(titles.points('GOAL +1ØØ and *10'), [100, 10])

    def test_rocket_league_titles(self):
        empty = picture()
        frames = clip((4, picture(['CENTER BALL', '+10'])), (6, empty), (4, picture(['GOAL', '+1ØØ'])),
                      (3, picture(['AERIAL GOAL', '+20'])), (3, empty), (3, picture(['HAT TRICK +25'])))
        found = titles.summarise(frames)
        self.assertEqual((found['game'], found['title']), ('Rocket League', 'Hat trick and aerial goal'))
        self.assertEqual(found['evidence'], [[5, 'Goal'], [7, 'Aerial goal'], [10, 'Hat trick']])

    def test_a_goal_needs_its_points_and_the_scoreboard_is_ignored(self):
        shots = (8, picture(['SHOT ON GOAL']))
        self.assertEqual(titles.summarise(clip(shots, (4, picture(['GOAL']))))['title'], '')
        table = picture(['SCORE GOALS ASSISTS SAVES SHOTS', 'SAVE'])
        self.assertEqual(titles.summarise(clip(shots, (6, table)))['title'], '')

    def test_siege_counts_each_kill_once(self):
        empty = picture(room='2F East Stairs')
        one = picture(['+100'], '2F East Stairs', ['+100', 'Kill'])
        two = picture([], '2F East Stairs', ['+100', 'Kill', '+100', 'Kill'])
        frames = clip((10, empty), (6, one), (4, two), (3, picture([], '2F East', ['+100', 'Kill'])), (12, empty),
                      (4, picture(['ROUND WON'])))
        found = titles.summarise(frames)
        self.assertEqual(found['title'], '2 kills in East Stairs, round won')
        self.assertEqual([e[0] for e in found['evidence']], [5, 8, 17.5])

    def test_assists_and_watching_are_not_the_players_plays(self):
        room = '1F Lobby'
        frames = clip((10, picture([], room)), (6, picture(['+75'], room, ['+75', 'Kill Assists'])),
                      (8, picture(['1 VS 3'], room, [], ['WATCHING someone'])), (4, picture(['ROUND WON'], room)))
        self.assertEqual(titles.summarise(frames)['title'], '')

    def test_a_clutch_needs_the_odds_and_the_win(self):
        room = '1F Lobby'
        fight = [(6, picture([], room)), (4, picture(['1 vs 3'], room)), (8, picture(['+100'], room, ['+100 Kill'])),
                 (8, picture([], room))]
        self.assertEqual(titles.summarise(clip(*fight, (4, picture(['ROUND WON']))))['title'],
                         '1v3 clutch, kill in Lobby')
        self.assertEqual(titles.summarise(clip(*fight, (4, picture(['ROUND LOST']))))['title'], 'Kill in Lobby')

    def test_other_footage_has_no_title(self):
        noise = clip((60, picture(['EXIT', 'Player_1'], 'Inventory', ['25'], ['Menu'])))
        self.assertEqual(titles.summarise(noise), dict(game='', title='', evidence=[]))
        self.assertEqual(titles.summarise([]), dict(game='', title='', evidence=[]))

    @unittest.skipUnless(FF.exists() and (BIN/'read_text.exe').exists(), 'The text reader is not built')
    def test_reads_a_rendered_hud(self):
        with tempfile.TemporaryDirectory() as temp:
            font = 'C\\:/Windows/Fonts/segoeuib.ttf'
            draw = ','.join(f"drawtext=fontfile='{font}':text='{text}':expansion=none:fontsize={size}:fontcolor=white:"
                            f"x={x}:y={y}:enable='between(t,{a},{b})'" for text, size, x, y, a, b in [
                                ('2F Piano Room', 20, 890, 828, 0, 9), ('+100', 24, 950, 480, 3, 5),
                                ('+100', 20, 1620, 540, 3, 7), ('Kill', 18, 1630, 566, 3, 7)])
            path = Path(temp)/'clip.mp4'
            sp.run([FF, '-v', 'error', '-f', 'lavfi', '-i', 'color=0x404850:s=1920x1080:r=60:d=9', '-vf', draw,
                    '-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-b:v', '8M', path], check=True, timeout=120)
            found = titles.summarise(titles.read(path))
            self.assertEqual(found['title'], 'Kill in Piano Room')
            self.assertAlmostEqual(found['evidence'][0][0], 3, delta=.6)


if __name__ == '__main__':
    unittest.main()
