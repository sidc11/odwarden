from odoo import http
from odoo.http import request


class LibraryController(http.Controller):

    @http.route('/library/books', type='http', auth='user', methods=['GET'])
    def books(self):
        books = request.env['library.book'].search_fetch([('state', '=', 'available')], ['name'], limit=80)
        return request.make_json_response([{'id': book.id, 'name': book.name} for book in books])

    @http.route('/library/profile', type='http', auth='user', methods=['POST'])
    def update_profile(self, **post):
        # Portal users have no write access to partners, not even to their own.
        values = {key: post[key].strip() for key in ('phone', 'city') if post.get(key)}
        if values:
            request.env.user.partner_id.sudo().write(values)
        return request.redirect('/my')
