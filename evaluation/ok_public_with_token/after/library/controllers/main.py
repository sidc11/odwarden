from odoo import http
from odoo.exceptions import AccessError, MissingError
from odoo.http import request

from odoo.addons.portal.controllers.portal import CustomerPortal


class LibraryController(CustomerPortal):

    @http.route('/library/books', type='http', auth='user', methods=['GET'])
    def books(self):
        books = request.env['library.book'].search_fetch([('state', '=', 'available')], ['name'], limit=80)
        return request.make_json_response([{'id': book.id, 'name': book.name} for book in books])

    @http.route('/my/loan/<int:loan_id>', type='http', auth='public', methods=['GET'])
    def loan_page(self, loan_id, access_token=None):
        try:
            loan_sudo = self._document_check_access('library.loan', loan_id, access_token=access_token)
        except (AccessError, MissingError):
            return request.redirect('/my')
        return request.make_json_response({
            'book': loan_sudo.book_id.name,
            'due': str(loan_sudo.date_due),
        })
