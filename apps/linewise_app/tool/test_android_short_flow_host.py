import unittest
import xml.etree.ElementTree as ET

from android_short_flow_host import file_target, midpoint, unique


class SafTargetTests(unittest.TestCase):
    def test_center_is_derived_from_the_observed_node(self):
        self.assertEqual(midpoint(ET.fromstring('<node bounds="[40,120][220,160]"/>')), (130, 140))

    def test_missing_or_invalid_geometry_never_yields_a_tap(self):
        for value in ['', '[40,120][20,160]', '[0,0][99999,10]']:
            with self.assertRaises(ValueError):
                midpoint(ET.Element('node', {'bounds': value}))

    def test_different_matching_rows_are_ambiguous(self):
        with self.assertRaises(ValueError):
            unique([ET.Element('node', {'bounds': '[0,0][10,10]'}),
                    ET.Element('node', {'bounds': '[0,20][10,30]'})])

    def test_duplicate_accessibility_nodes_for_one_bound_do_not_guess_another_row(self):
        node = ET.Element('node', {'bounds': '[0,0][10,10]'})
        self.assertIs(unique([node, node]), node)
        self.assertIsNone(unique([]))

    def test_search_field_text_is_not_a_file_result(self):
        filename='OMP-short-case.wav'
        search=ET.Element('node',{'text':filename,'class':'android.widget.EditText',
            'resource-id':'picker:id/search_src_text','bounds':'[0,0][100,20]'})
        result=ET.Element('node',{'text':filename,'class':'android.widget.TextView','bounds':'[0,30][100,60]'})
        self.assertIs(file_target([search,result],filename),result)
        self.assertIsNone(file_target([search],filename))


if __name__ == '__main__':
    unittest.main()
