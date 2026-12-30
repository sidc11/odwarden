{
    'name': "Library",
    'version': '1.0',
    'category': 'Services',
    'summary': "Books, loans and reservations",
    'depends': ['mail', 'portal'],
    'data': [
        'security/library_groups.xml',
        'security/ir.access.csv',
    ],
    'assets': {
        'web.assets_backend': [
            'library/static/src/**/*',
        ],
    },
    'author': "Example",
    'license': 'LGPL-3',
}
